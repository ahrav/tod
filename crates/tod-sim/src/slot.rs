//! The slot context: one simulated worker's kernel handle over its wrapped ports, and the marks around each verb.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::message::is_owner_bound;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{
    IndexEntry, PAGE_BOUND, Record, RecordStore, TRANSACTION_BOUND, Versioned,
};
use tod_core::predicates::{Concern, Snapshot, Tally, Violation};
use tod_core::records::{
    ClaimState, CompartmentId, CorrelationId, DestinationId, Event, EventStatus, EvidenceRef,
    FencingToken, Key, Link, Operation, OperationId, OperationState, OperationState::Intended,
    Origin, Scope, ScopeId, Serves, SourceId, Task, TaskId, TaskState, Timestamp, Wait, WaitState,
    WorkerId,
};
use tod_core::verbs::{IntakeHealth, Lease, StepEnd};
use tod_kernel::{Kernel, KernelError};

use crate::ports::{Engine, Probe, Reading, SlotId, Stage, Verb, Window, hold};
use crate::report::{Counts, Word};
use crate::seed::below;
use crate::world::{Filled, World};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Fault,
    Liveness,
}

/// A held attempt waits for this state to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    /// The run's applied commits in the fault phase, and its applied commits with a put in the liveness phase.
    commits: u64,
    /// The store's time.
    at: Timestamp,
    /// The world's count of pushes.
    pushes: usize,
    phase: Phase,
}

/// An attempt's key in the memory: an action name, which carries its role, and two plan ordinals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Attempt(pub &'static str, pub usize, pub usize);

#[derive(Clone)]
pub struct Shared {
    pub world: Arc<World>,
    pub engine: Arc<dyn Engine>,
    pub applied: Arc<AtomicU64>,
    /// The run's count of applied commits that put at least one record, which the stamp reads in the liveness
    /// phase. Guard-only commits preserve record versions.
    pub written: Arc<AtomicU64>,
    pub words: BTreeSet<Word>,
    /// The sink of a slot's decision records, called with the slot, the decision's kind and the kind's value
    /// ahead of the verb the decision chose. The engine's sink adds the slot's count of port calls and pushes
    /// the record to the trace.
    pub decide: Arc<dyn Fn(SlotId, u16, u64) + Send + Sync>,
}

#[derive(Default)]
pub(crate) struct Evidence {
    pub(crate) changed: BTreeSet<Word>,
    pub(crate) counters: Counts,
}

pub struct SlotContext {
    slot: SlotId,
    shared: Shared,
    filled: Filled,
    stream: InMemoryEntropy,
    phase: Phase,
    pub(crate) evidence: Arc<Mutex<Evidence>>,
    pending_words: bool,
    /// Per attempt, the stamp it is held on and whether its last answer was `Contended`.
    memory: BTreeMap<Attempt, (Stamp, bool)>,
    lease: Option<Lease>,
}

impl SlotContext {
    /// # Panics
    ///
    /// As `World::fill`: at the reserved slot number, and where the slot's clock leaves the timestamp range or
    /// the time range of an id.
    pub fn new(slot: SlotId, shared: Shared, stream: InMemoryEntropy, offset: i64) -> Self {
        let filled = shared.world.fill(slot, offset, Arc::clone(&shared.engine));
        Self {
            slot,
            shared,
            filled,
            stream,
            phase: Phase::Fault,
            evidence: Arc::default(),
            pending_words: false,
            memory: BTreeMap::new(),
            lease: None,
        }
    }

    /// A fresh worker takes the slot: it keeps the slot's stream, counters and reported words, and starts with
    /// no lease value and an empty memory, since a fresh worker knows only what the store holds.
    ///
    /// # Panics
    ///
    /// As `World::fill`, where the slot's clock leaves the timestamp range or the time range of an id.
    pub fn refill(&mut self, offset: i64) {
        let engine = Arc::clone(&self.shared.engine);
        self.filled = self.shared.world.fill(self.slot, offset, engine);
        self.memory.clear();
        self.lease = None;
    }

    pub const fn worker(&self) -> WorkerId {
        self.filled.worker
    }

    pub fn is_dead(&self) -> bool {
        self.filled.gate.is_dead()
    }

    pub fn world(&self) -> &World {
        &self.shared.world
    }

    pub fn clock(&self) -> Timestamp {
        self.shared.world.slot_time(self.slot)
    }

    /// The slot's wrapped record store, the one its kernel commits through. A role that acts as the host
    /// itself, with a commit that is no kernel verb, calls it; each call takes its grant from the engine as a
    /// verb's does, outside every verb mark.
    pub fn store(&self) -> &Arc<dyn RecordStore> {
        &self.filled.store
    }

    /// Marks the start of `verb` with `lease`, hands the kernel to `run` and marks the verb's end. The engine
    /// records the verb and the lease at the start mark; the context keeps no copy of either. `run` makes the
    /// one kernel call that `verb` names, under `lease` where the verb is fenced; a panic inside `run` unwinds
    /// past the end mark to the engine.
    ///
    /// # Panics
    ///
    /// On `Verb::IntakeHealth`, whose form is `probe`; where `lease` is present for a verb that is not fenced;
    /// and where `lease` is absent for a fenced verb (`CommitStep`, `RegisterWait`, `RequestEffect`,
    /// `Dispatch`).
    pub fn call<T>(
        &mut self,
        verb: Verb,
        lease: Option<&Lease>,
        run: impl FnOnce(&Kernel) -> Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        use Verb as V;
        let fenced = match verb {
            V::IntakeHealth(_) => panic!("intake_health goes through probe"),
            V::CommitStep { .. } | V::RegisterWait(_) | V::RequestEffect(_) | V::Dispatch(_) => {
                true
            }
            V::Intake(_)
            | V::Bind(_)
            | V::Claim(_)
            | V::SettleWait(..)
            | V::RecordReceipt(_)
            | V::Reconcile(_)
            | V::CancelTask(_) => false,
        };
        assert!(fenced == lease.is_some(), "a lease marks a fenced verb");
        let engine = &self.shared.engine;
        engine.start(self.slot, &verb, lease);
        let result = run(&self.filled.kernel);
        if let Err(error) = &result {
            engine.answered(self.slot, error);
        }
        engine.end(self.slot, &verb, None);
        result
    }

    /// `call`'s form for `intake_health`. The probe is judged where neither the run's count of applied commits
    /// nor the store's time moved inside the call; the end mark carries the answer with that fact, which the
    /// probe also returns.
    pub fn probe(&mut self, source: &SourceId) -> Result<(IntakeHealth, bool), KernelError> {
        let verb = Verb::IntakeHealth(source.clone());
        let engine = &self.shared.engine;
        engine.start(self.slot, &verb, None);
        let before = (self.applied(), self.shared.world.store_time());
        let result = self.filled.kernel.intake_health(source);
        let judged = before == (self.applied(), self.shared.world.store_time());
        let probe = result.map(|answer| Probe { answer, judged });
        engine.end(self.slot, &verb, probe.as_ref().ok());
        probe.map(|probe| (probe.answer, probe.judged))
    }

    /// Takes one of `candidates`, each with its plan ordinal, by a draw from the slot's stream, and records the
    /// choice under `kind`: the high 32 bits of the value encode the candidate count and the low 32 bits the
    /// chosen plan ordinal. With no candidate it returns `None` before any draw or record.
    ///
    /// # Panics
    ///
    /// Where the count or the chosen ordinal exceeds `u32::MAX`.
    pub fn pick<T>(&mut self, kind: u16, mut candidates: Vec<(usize, T)>) -> Option<T> {
        let count = u64::from(u32::try_from(candidates.len()).expect("a count fits in u32"));
        if count == 0 {
            return None;
        }
        let at = usize::try_from(self.draw(count)).expect("a draw below the count fits");
        let (ordinal, chosen) = candidates.swap_remove(at);
        let ordinal = u64::from(u32::try_from(ordinal).expect("a plan ordinal fits in u32"));
        self.decide(kind, (count << 32) | ordinal);
        Some(chosen)
    }

    /// Hands the slot's decision of `kind` with `value` to `Shared::decide`, ahead of the verb it chose; the
    /// engine adds the slot's count of port calls.
    pub fn decide(&mut self, kind: u16, value: u64) {
        (self.shared.decide)(self.slot, kind, value);
    }

    /// Draws below `bound` from the slot's workload stream. A hold, which sees `&SlotContext`, draws nothing.
    ///
    /// # Panics
    ///
    /// Where `bound` is 0.
    pub fn draw(&mut self, bound: u64) -> u64 {
        below(&self.stream, bound)
    }

    pub const fn phase(&self) -> Phase {
        self.phase
    }

    pub const fn set_phase(&mut self, phase: Phase) {
        self.phase = phase;
    }

    /// `true` in the fault phase where the run enables `word`.
    pub fn enabled(&self, word: Word) -> bool {
        self.phase == Phase::Fault && self.shared.words.contains(&word)
    }

    /// Reports a word whose role action changed an event.
    pub fn changed(&mut self, word: Word) {
        hold(&self.evidence, "the slot's evidence")
            .changed
            .insert(word);
        self.pending_words = true;
    }

    pub fn take_changed(&mut self) -> BTreeSet<Word> {
        if !std::mem::take(&mut self.pending_words) {
            return BTreeSet::new();
        }
        std::mem::take(&mut hold(&self.evidence, "the slot's evidence").changed)
    }

    pub fn count(&mut self, name: &'static str) {
        let mut evidence = hold(&self.evidence, "the slot's evidence");
        let count = evidence.counters.entry(name).or_insert(0);
        *count = count.saturating_add(1);
    }

    /// Returns an owned snapshot so the caller can read the counts after the evidence lock is released.
    pub fn counters(&self) -> Counts {
        hold(&self.evidence, "the slot's evidence").counters.clone()
    }

    pub fn applied(&self) -> u64 {
        self.shared.applied.load(Ordering::Relaxed)
    }

    pub fn stamp(&self) -> Stamp {
        let commits = match self.phase {
            Phase::Fault => self.applied(),
            Phase::Liveness => self.shared.written.load(Ordering::Relaxed),
        };
        Stamp {
            commits,
            at: self.shared.world.store_time(),
            pushes: self.shared.world.pushed(),
            phase: self.phase,
        }
    }

    /// `true` where the memory holds `attempt` with the current stamp, so a move of any part of the stamp, by
    /// any slot, releases the attempt.
    pub fn tried(&self, attempt: Attempt) -> bool {
        self.memory
            .get(&attempt)
            .is_some_and(|(stamp, _)| *stamp == self.stamp())
    }

    /// Holds `attempt` on `stamp`, unmarked, after an answer other than `Contended`.
    pub fn remember(&mut self, attempt: Attempt, stamp: Stamp) {
        self.memory.insert(attempt, (stamp, false));
    }

    /// Holds `attempt` on `stamp`, marked, after the answer `Contended`.
    pub fn remember_contended(&mut self, attempt: Attempt, stamp: Stamp) {
        self.memory.insert(attempt, (stamp, true));
    }

    /// Drops `attempt` from the memory, so the slot may make the attempt again.
    pub fn forget(&mut self, attempt: Attempt) {
        self.memory.remove(&attempt);
    }

    /// The memory returns attempts whose last answer was `Contended` and whose stored stamp matches the current
    /// stamp.
    pub fn held_contended(&self) -> Vec<Attempt> {
        let now = self.stamp();
        let held = self
            .memory
            .iter()
            .filter(|(_, (stamp, contended))| *contended && *stamp == now);
        held.map(|(attempt, _)| *attempt).collect()
    }

    pub const fn lease(&self) -> Option<&Lease> {
        self.lease.as_ref()
    }

    pub fn keep_lease(&mut self, lease: Lease) {
        self.lease = Some(lease);
    }

    pub fn drop_lease(&mut self) {
        self.lease = None;
    }

    pub fn window(&self, stage: Stage) -> Option<Window> {
        self.shared.engine.window(self.slot, stage)
    }
}

/// A verb's start mark as the engine records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub slot: SlotId,
    pub verb: Verb,
    pub lease: Option<Lease>,
}

fn rule(function: &'static str, judged: bool) -> Tally {
    let premises = BTreeMap::from([(function, u64::from(judged))]);
    Tally::new(Vec::new(), premises, BTreeMap::new())
}

fn fail(tally: &mut Tally, function: &'static str, clause: &'static str, key: Key) {
    let violation = Violation::new(function, clause, Concern::Key(key));
    tally.violations.push(violation);
}

/// I1.f requires each event named in `handled` to exist in `after` with status `Handled` and a task matching
/// the mark's optional lease task. I6.g requires each named wait to be stored under its key and each named
/// destination to hold an operation of the lease's task; a mark with no lease judges no destination. `after` is
/// the snapshot after the first commit that the marked slot's own port call applies inside the verb. Only
/// `CommitStep` marks count toward the premise.
/// A wait satisfies the continuation requirement only when it belongs to the lease's task.
pub fn commit_step(mark: &Mark, after: &Snapshot) -> Tally {
    const NAME: &str = "commit_step";
    let Verb::CommitStep {
        then,
        handled,
        waits,
        destinations,
    } = &mark.verb
    else {
        return rule(NAME, false);
    };
    let task = mark.lease.as_ref().map(|lease| lease.task);
    let mut tally = rule(NAME, true);
    let missing_continuation = *then == StepEnd::Continue
        && !handled.is_empty()
        && destinations.is_empty()
        && !waits
            .iter()
            .any(|&id| after.wait(id).is_some_and(|wait| Some(wait.task) == task));
    for &id in handled {
        let event = after.event(id).filter(|event| event.task.is_some());
        if missing_continuation
            || !event
                .is_some_and(|event| event.status == EventStatus::Handled && event.task == task)
        {
            fail(&mut tally, NAME, "I1.f", Key::Event(id));
        }
    }
    for &id in waits {
        if after.wait(id).is_none() {
            fail(&mut tally, NAME, "I6.g", Key::Wait(id));
        }
    }
    let Some(task) = task else {
        return tally;
    };
    for to in destinations {
        let mut ours = after.operations();
        if !ours.any(|held| held.task == task && held.destination == *to) {
            fail(&mut tally, NAME, "I6.g", Key::Task(task));
        }
    }
    tally
}

/// Registration must settle the new wait if, at registration start, a `Pending` event matches the wait's
/// correlation id and the compartment of the lease's task row in `start`, and is unbound or bound to the lease's
/// task. Where `start` holds no row of that task, an event of any compartment matches. The settled wait names
/// the lease's task and stands in the compartment of that task's row, where `start` holds the row.
/// Each such call counts one premise. `start` is the last snapshot before the slot's start
/// mark and `after` the snapshot after the call's own commit; the engine picks that commit, the one whose puts
/// hold the wait's key.
///
/// When `start` contains the lease's task row, each wait the call stores must match the row's compartment. A
/// mismatch fails clause `registration` at the wait's key and counts no premise. The call stores a wait whose
/// key `start` lacks and `after` holds: the wait of a `RegisterWait` mark, and each wait of a `CommitStep` mark
/// for which `wait.task` equals `lease.task`.
pub fn registration(mark: &Mark, start: &Snapshot, after: &Snapshot) -> Tally {
    const NAME: &str = "registration";
    let Some(lease) = &mark.lease else {
        return rule(NAME, false);
    };
    let home = start.task(lease.task).map(|task| task.compartment);
    let (named, mut tally) = match &mark.verb {
        Verb::RegisterWait(id) => (
            std::slice::from_ref(id),
            settles(*id, lease, home, start, after),
        ),
        Verb::CommitStep { waits, .. } => (waits.as_slice(), rule(NAME, false)),
        _ => return rule(NAME, false),
    };
    let registers = matches!(mark.verb, Verb::RegisterWait(_));
    let mut judged = BTreeSet::new();
    for &id in named.iter().filter(|&&id| judged.insert(id)) {
        let stored = after.wait(id).filter(|_| start.wait(id).is_none());
        let stored = stored.filter(|wait| registers || wait.task == lease.task);
        if stored.is_some_and(|wait| home.is_some_and(|home| wait.compartment != home)) {
            fail(&mut tally, NAME, NAME, Key::Wait(id));
        }
    }
    tally
}

/// `chain` returns the scopes in `snapshot` from `scope` to the root, in that order. It returns `None` for a
/// chain with an absent or ill-formed row, a repeated scope, or the store's own scope.
fn chain(snapshot: &Snapshot, scope: ScopeId) -> Option<Vec<&Scope>> {
    let (mut chain, mut next) = (Vec::<&Scope>::new(), Some(scope));
    while let Some(id) = next {
        if id == ScopeId::STORE || chain.iter().any(|held| held.id == id) {
            return None;
        }
        let held = snapshot.records().get(&Key::Scope(id))?;
        let Record::Scope(held) = held.record() else {
            return None;
        };
        next = held.is_well_formed().then_some(held.parent)?;
        chain.push(held);
    }
    Some(chain)
}

fn store_paused(snapshot: &Snapshot) -> bool {
    let store = snapshot.records().get(&Key::Scope(ScopeId::STORE));
    store.is_some_and(
        |held| matches!(held.record(), Record::Scope(scope) if scope.paused_at.is_some()),
    )
}

pub type Counted = Vec<(Key, u64)>;

/// Why a snapshot fails the protected check of a finish.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unproven {
    Task,
    Chain,
    Blobs,
    Disputed,
    Unverified,
}

/// If any counting link has zero or multiple blob references, `judge` returns `Unproven::Blobs` before
/// checking any claim state.
fn judge(snapshot: &Snapshot, task: TaskId) -> Result<Counted, Unproven> {
    let task = snapshot.task(task).ok_or(Unproven::Task)?;
    let Serves::Finding(finding) = task.serves else {
        return Ok(Vec::new());
    };
    let chain = chain(snapshot, task.scope).ok_or(Unproven::Chain)?;
    let mut rows = Vec::new();
    for scope in &chain {
        let key = Key::Scope(scope.id);
        let held = snapshot.records().get(&key).ok_or(Unproven::Chain)?;
        rows.push((key, held.version()));
    }
    let counts = |link: &Link| {
        link.to == finding
            && link.origin == Origin::Owner
            && link.kind.as_str() == "judges"
            && chain
                .iter()
                .all(|scope| scope.authority.can_read(link.compartment))
    };
    let mut links = Vec::new();
    for (key, held) in snapshot.records() {
        let Record::Link(link) = held.record() else {
            continue;
        };
        if !counts(link) {
            continue;
        }
        let blob = |piece: &&EvidenceRef| matches!(piece, EvidenceRef::Blob(_));
        let mut blobs = link.evidence.iter().filter(blob);
        let (Some(copy), None) = (blobs.next(), blobs.next()) else {
            return Err(Unproven::Blobs);
        };
        links.push((key, held.version(), copy));
    }
    for (key, version, copy) in links {
        let results: Vec<(&Key, u64, ClaimState)> = snapshot
            .records()
            .iter()
            .filter_map(|(key, held)| match held.record() {
                Record::Claim(claim)
                    if claim.subject == finding && claim.evidence.first() == Some(copy) =>
                {
                    Some((key, held.version(), claim.state))
                }
                _ => None,
            })
            .collect();
        if results.iter().any(|row| row.2 == ClaimState::Disputed) {
            return Err(Unproven::Disputed);
        }
        let verified = results.iter().find(|row| row.2 == ClaimState::Verified);
        let verified = verified.ok_or(Unproven::Unverified)?;
        rows.push((key.clone(), version));
        rows.push((verified.0.clone(), verified.1));
    }
    Ok(rows)
}

pub fn counted(snapshot: &Snapshot, task: TaskId) -> Option<Counted> {
    judge(snapshot, task).ok()
}

pub fn unproven(snapshot: &Snapshot, task: TaskId) -> Option<Unproven> {
    judge(snapshot, task).err()
}

pub fn protected(snapshot: &Snapshot, task: TaskId) -> bool {
    counted(snapshot, task).is_some()
}

/// `holds` tests whether `snapshot` supports the refusal on this ground.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ground {
    Unproven(TaskId),
    Denied(OperationId),
    /// A chain of `least` scopes from `scope` puts the verb's commit past `TRANSACTION_BOUND`.
    TooLarge {
        scope: ScopeId,
        least: usize,
    },
    /// For a continuing or parking step over `TRANSACTION_BOUND`, one snapshot must show `task` running.
    Step {
        task: TaskId,
        park: bool,
        wait: Option<CorrelationId>,
        kept: Option<(Vec<DestinationId>, usize)>,
    },
    Plan {
        task: TaskId,
        token: FencingToken,
        verb: Verb,
        refusal: Refusal,
    },
    /// `Ground::Found` holds when `found` derives `answer` from a single snapshot.
    Found {
        task: TaskId,
        token: FencingToken,
        verb: Verb,
        answer: Found,
    },
}

/// `Found::Sent` witnesses a matching operation past `Intended`; `Found::Stored` carries the matching wait's
/// state; `Found::Settled` carries the `Confirmed`, `Failed` or `Unknown` state of the dispatched operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Sent,
    Stored(WaitState),
    Settled(OperationState),
}

impl Found {
    pub const STORED: [Self; 4] = [
        Self::Stored(WaitState::Open),
        Self::Stored(WaitState::Completed),
        Self::Stored(WaitState::TimedOut),
        Self::Stored(WaitState::Cancelled),
    ];

    pub const SETTLED: [Self; 3] = [
        Self::Settled(OperationState::Confirmed),
        Self::Settled(OperationState::Failed),
        Self::Settled(OperationState::Unknown),
    ];

    #[must_use]
    pub const fn stage(self) -> Stage {
        match self {
            Self::Sent => Stage::Sent,
            Self::Stored(state) => Stage::Stored(state),
            Self::Settled(state) => Stage::Settled(state),
        }
    }
}

/// `planned` and `found` use the same lease check for an existing task.
fn fenced(held: &Task, token: FencingToken) -> bool {
    let granted = (1..u64::MAX).contains(&token.get());
    held.fencing_token == token && granted && held.lease_holder.is_some() && held.is_well_formed()
}

/// Under a lease that `fenced` accepts, `found` returns `Sent` for a request whose operation of `task` at the
/// destination is past `Intended`, `Stored` with the state of the wait that `task` registered, and `Settled`
/// with the state of a dispatched operation of `task` in the task's compartment that is `Confirmed`, `Failed`
/// or `Unknown`.
#[must_use]
pub fn found(view: &Snapshot, task: TaskId, token: FencingToken, verb: &Verb) -> Option<Found> {
    let held = view.task(task)?;
    if !fenced(held, token) {
        return None;
    }
    match verb {
        Verb::RequestEffect(to) => {
            let mut stored = view.operations();
            let past = stored
                .any(|held| held.task == task && held.destination == *to && held.state != Intended);
            past.then_some(Found::Sent)
        }
        Verb::RegisterWait(id) => {
            let stored = view.wait(*id).filter(|stored| stored.task == task);
            stored.map(|stored| Found::Stored(stored.state))
        }
        Verb::Dispatch(id) => {
            let own =
                |stored: &&Operation| stored.task == task && stored.compartment == held.compartment;
            let answer = Found::Settled(view.operation(*id).filter(own)?.state);
            Found::SETTLED.contains(&answer).then_some(answer)
        }
        _ => None,
    }
}

/// `Refusal` classifies errors from planning `CommitStep`, `RegisterWait`, and `RequestEffect`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Illegal,
    Foreign,
    Absent,
}

impl Refusal {
    pub const ALL: [Self; 3] = [Self::Illegal, Self::Foreign, Self::Absent];

    #[must_use]
    pub const fn of(error: &KernelError) -> Option<Self> {
        match error {
            KernelError::IllegalTransition => Some(Self::Illegal),
            KernelError::WrongTask => Some(Self::Foreign),
            KernelError::NotFound(Key::Task(_) | Key::Event(_)) => Some(Self::Absent),
            _ => None,
        }
    }

    #[must_use]
    pub const fn stage(self) -> Stage {
        match self {
            Self::Illegal => Stage::Illegal,
            Self::Foreign => Stage::Foreign,
            Self::Absent => Stage::Absent,
        }
    }
}

/// `planned` returns the first refusal in the kernel's check order for `verb` over `view`. A missing task
/// returns `Some(Absent)`. `planned` returns `None` on a token mismatch or failed lease check.
#[must_use]
pub fn planned(view: &Snapshot, task: TaskId, token: FencingToken, verb: &Verb) -> Option<Refusal> {
    use Refusal::{Absent, Foreign, Illegal};
    let Some(held) = view.task(task) else {
        return Some(Absent);
    };
    if !fenced(held, token) {
        return None;
    }
    let idle = held.state != TaskState::Running;
    let (then, handled, waits, bare) = match verb {
        Verb::RequestEffect(to) => {
            let mut stored = view.operations();
            let past = stored
                .any(|held| held.task == task && held.destination == *to && held.state != Intended);
            return (idle && !past).then_some(Illegal);
        }
        Verb::RegisterWait(id) => {
            return match view.wait(*id) {
                Some(stored) if stored.task != task => Some(Foreign),
                None if idle => Some(Illegal),
                _ => None,
            };
        }
        Verb::CommitStep {
            then,
            handled,
            waits,
            destinations,
        } => (*then, handled, waits, destinations.is_empty()),
        _ => return None,
    };
    if idle {
        return Some(Illegal);
    }
    let completes = |event: &&Event, id: CorrelationId| {
        event.correlation_id == Some(id)
            && event.status == EventStatus::Pending
            && event.compartment == held.compartment
            && event.task.is_none_or(|bound| bound == task)
    };
    let mut named = BTreeMap::new();
    let (mut chosen, mut unlisted, mut opened) = (BTreeSet::new(), false, false);
    for &id in waits {
        if named.contains_key(&id) {
            continue;
        }
        if let Some(stored) = view.wait(id) {
            named.insert(id, (stored.task, stored.state, false));
            continue;
        }
        let completion = view.events().find(|event| completes(event, id));
        let state = completion.map_or(WaitState::Open, |_| WaitState::Completed);
        if let Some(event) = completion {
            unlisted |= !handled.contains(&event.id);
            chosen.insert(event.id);
        }
        opened |= state == WaitState::Open;
        named.insert(id, (task, state, true));
    }
    for id in handled {
        if chosen.contains(id) {
            continue;
        }
        let Some(event) = view.event(*id) else {
            return Some(Absent);
        };
        if event.task != Some(task) {
            return Some(Foreign);
        }
        if let Some(id) = event.correlation_id
            && event.status == EventStatus::Pending
        {
            let state = match named.get(&id) {
                Some(&(_, state, put)) if put || state != WaitState::Open => Some(state),
                _ => view.wait(id).map(|stored| stored.state),
            };
            if state.is_none_or(|state| state == WaitState::Open) {
                return Some(Illegal);
            }
        }
    }
    let own = named.values().any(|&(owner, _, _)| owner == task);
    let open = |stored: &Wait| stored.task == task && stored.state == WaitState::Open;
    let refused = match then {
        StepEnd::Continue => !handled.is_empty() && !own && bare,
        StepEnd::Park => unlisted || !(opened || view.waits().any(open)),
        StepEnd::Finish => opened || view.waits().any(open),
    };
    refused.then_some(Illegal)
}

impl Ground {
    #[must_use]
    pub const fn stage(&self) -> Stage {
        match self {
            Self::Unproven(_) => Stage::Protected,
            Self::Denied(_) => Stage::Denied,
            Self::TooLarge { .. } => Stage::Size,
            Self::Step { .. } => Stage::Step,
            Self::Plan { refusal, .. } => refusal.stage(),
            Self::Found { answer, .. } => answer.stage(),
        }
    }

    #[must_use]
    pub fn holds(&self, snapshot: &Snapshot) -> bool {
        match self {
            Self::Unproven(task) => !protected(snapshot, *task),
            Self::Denied(id) => denied(snapshot, *id),
            Self::TooLarge { scope, least } => {
                chain(snapshot, *scope).is_some_and(|chain| chain.len() >= *least)
            }
            Self::Step {
                task,
                park,
                wait,
                kept,
            } => {
                let running = |held: &&tod_core::records::Task| held.state == TaskState::Running;
                let Some(held) = snapshot.task(*task).filter(running) else {
                    return false;
                };
                if let Some((once, slack)) = kept {
                    let sent = |to: &&DestinationId| {
                        let ours = snapshot.operations();
                        let mut ours =
                            ours.filter(|held| held.task == *task && held.destination == **to);
                        let first = ours.next().filter(|held| held.state != Intended);
                        first.is_some() && ours.next().is_none()
                    };
                    if once.iter().filter(sent).count() > *slack {
                        return false;
                    }
                }
                let open = |wait: &tod_core::records::Wait| {
                    wait.task == *task && wait.state == WaitState::Open
                };
                let completes = |event: &tod_core::records::Event| {
                    event.correlation_id == *wait
                        && event.status == EventStatus::Pending
                        && event.compartment == held.compartment
                        && event.task.is_none_or(|bound| bound == *task)
                };
                let unstored = wait.is_some_and(|id| snapshot.wait(id).is_none());
                match (*park, unstored) {
                    (false, _) => true,
                    (true, true) => !snapshot.events().any(completes),
                    (true, false) => snapshot.waits().any(open),
                }
            }
            Self::Plan {
                task,
                token,
                verb,
                refusal,
            } => planned(snapshot, *task, *token, verb) == Some(*refusal),
            Self::Found {
                task,
                token,
                verb,
                answer,
            } => found(snapshot, *task, *token, verb) == Some(*answer),
        }
    }
}

/// `denied` tests the send gate for operation `id`. A denial requires both the operation row and its task row.
#[must_use]
pub fn denied(snapshot: &Snapshot, id: OperationId) -> bool {
    let Some(operation) = snapshot.operation(id) else {
        return false;
    };
    let Some(task) = snapshot.task(operation.task) else {
        return false;
    };
    let to = &operation.destination;
    let granted = chain(snapshot, task.scope).is_some_and(|chain| {
        chain
            .iter()
            .all(|scope| scope.paused_at.is_none() && scope.authority.can_publish(to))
    });
    store_paused(snapshot) || !granted || (task.exposed && task.read_private)
}

/// `Bind` and leased `Dispatch` commits count four entries besides the scope chain toward `TRANSACTION_BOUND`.
#[must_use]
pub fn grounds(
    verb: &Verb,
    lease: Option<&Lease>,
    snapshot: &Snapshot,
    judged: bool,
) -> Vec<Ground> {
    let least = |beside: usize| (TRANSACTION_BOUND + 1).saturating_sub(beside);
    let mut grounds = Vec::new();
    match (verb, lease) {
        (Verb::Bind(event), _) => {
            if let Some(event) = snapshot.event(*event) {
                let scope = event.scope;
                grounds.push(Ground::TooLarge {
                    scope,
                    least: least(4),
                });
            }
        }
        (Verb::Dispatch(id), Some(lease)) => {
            let held = snapshot.operation(*id);
            if held.is_some_and(|held| !is_owner_bound(&held.destination)) {
                grounds.push(Ground::Denied(*id));
            }
            if let Some(task) = snapshot.task(lease.task) {
                let scope = task.scope;
                grounds.push(Ground::TooLarge {
                    scope,
                    least: least(4),
                });
            }
        }
        (
            Verb::CommitStep {
                then,
                handled,
                waits,
                destinations,
            },
            Some(lease),
        ) if *then != StepEnd::Finish && destinations.len() + 2 > TRANSACTION_BOUND => {
            let park = *then == StepEnd::Park && waits.len() <= 1;
            let (task, wait) = (lease.task, waits.first().copied());
            let exact = *then == StepEnd::Continue && waits.is_empty();
            let kept = exact.then(|| {
                let named = |to: &DestinationId| destinations.iter().filter(|at| *at == to).count();
                let once = destinations.iter().filter(|to| named(to) == 1);
                let entries = destinations.len() + handled.len() + 2;
                (once.cloned().collect(), entries - TRANSACTION_BOUND - 1)
            });
            grounds.push(Ground::Step {
                task,
                park,
                wait,
                kept,
            });
        }
        (
            Verb::CommitStep {
                then: StepEnd::Finish,
                handled,
                waits,
                ..
            },
            Some(lease),
        ) => {
            if judged {
                grounds.push(Ground::Unproven(lease.task));
            }
            if let Some(task) = snapshot.task(lease.task) {
                let chained = matches!(task.serves, Serves::Finding(_));
                let beside = 2 + handled.len() + waits.len();
                let least = if chained { least(beside) } else { usize::MAX };
                let scope = task.scope;
                grounds.push(Ground::TooLarge { scope, least });
            }
        }
        _ => {}
    }
    let plans = matches!(
        verb,
        Verb::CommitStep { .. } | Verb::RegisterWait(_) | Verb::RequestEffect(_)
    );
    if let Some(lease) = lease.filter(|_| plans) {
        grounds.extend(Refusal::ALL.map(|refusal| Ground::Plan {
            task: lease.task,
            token: lease.token,
            verb: verb.clone(),
            refusal,
        }));
    }
    let answers: &[Found] = match verb {
        Verb::RequestEffect(_) => &[Found::Sent],
        Verb::RegisterWait(_) => &Found::STORED,
        Verb::Dispatch(_) => &Found::SETTLED,
        _ => &[],
    };
    if let Some(lease) = lease {
        grounds.extend(answers.iter().map(|&answer| Ground::Found {
            task: lease.task,
            token: lease.token,
            verb: verb.clone(),
            answer,
        }));
    }
    grounds
}

pub const PAST_ROOM: &str = "finish.past_room";

pub const UNCOUNTED: &str = "finish.uncounted";

pub const COMPOSED: &str = "finish.composed";

pub const REREAD: &str = "finish.reread";

const ALONE: bool = false;

/// `last` indexes the most recent page for this walk in `reads`.
struct Walk<'a> {
    last: usize,
    rows: Vec<&'a Versioned>,
}

impl Walk<'_> {
    fn pairs(&self) -> Vec<(Key, u64)> {
        let pair = |held: &&Versioned| (held.record().key(), held.version());
        self.rows.iter().map(pair).collect()
    }
}

/// The whole walks of `entry` in `reads`, in call order. A walk starts at a page read with no cursor, goes on
/// with each page read from the key of the last row before it, and ends at its first page that is not full.
/// `walks` returns `None` when a page violates the cursor sequence or `reads` ends with a walk open.
fn walks<'a>(reads: &'a [Reading], entry: &IndexEntry) -> Option<Vec<Walk<'a>>> {
    let (mut whole, mut open) = (Vec::new(), None::<Walk<'a>>);
    for (at, seen) in reads.iter().enumerate() {
        let Reading::Page {
            entry: read,
            after,
            full,
            rows,
        } = seen
        else {
            continue;
        };
        if read != entry {
            continue;
        }
        let cursor = |walk: &Walk<'a>| walk.rows.last().map(|held| held.record().key());
        let mut walk = match (after, open.take()) {
            (None, None) => Walk {
                last: at,
                rows: Vec::new(),
            },
            (Some(key), Some(walk)) if cursor(&walk).as_ref() == Some(key) => walk,
            _ => return None,
        };
        walk.last = at;
        walk.rows.extend(rows);
        if *full {
            open = Some(walk);
        } else {
            whole.push(walk);
        }
    }
    open.is_none().then_some(whole)
}

/// `reread` checks the finishing plan's reads and names the clause that fails. The plan's reads start at the
/// last read of the task's row by key. A task that serves no finding passes.
fn reread(
    after: &Snapshot,
    reads: &[Reading],
    task: TaskId,
    room: usize,
) -> Result<(), &'static str> {
    let Some(Serves::Finding(finding)) = after.task(task).map(|held| held.serves) else {
        return Ok(());
    };
    let fence = Key::Task(task);
    let read_fence = |seen: &Reading| matches!(seen, Reading::Row(key, _) if *key == fence);
    let plan = reads.iter().rposition(read_fence).ok_or("reads.plan")?;
    let plan = &reads[plan..];
    let links = walks(plan, &IndexEntry::OwnerLinkTo(finding)).ok_or("reads.plan")?;
    let results = walks(plan, &IndexEntry::ResultOf(finding)).ok_or("reads.plan")?;
    let first = links.first().ok_or("reads.plan")?;
    let judges = |record: &Record| match record {
        Record::Link(link) => link.to == finding,
        Record::Claim(claim) => claim.subject == finding,
        _ => false,
    };
    let kept = after.records().values();
    let kept = kept.filter(|held| !judges(held.record())).cloned();
    let claims = results.first().into_iter().flat_map(|walk| &walk.rows);
    let walked = first.rows.iter().chain(claims);
    let records = kept.chain(walked.map(|held| (*held).clone()));
    let sources = after.sources().values().cloned();
    let destinations = after.destinations().values().cloned();
    let view = Snapshot::new(after.at(), records, sources, destinations);
    let rows = counted(&view, task).filter(|rows| stands(rows, after, room));
    let rows = rows.ok_or("reads.verdict")?;
    let counts = rows.iter().any(|(key, _)| matches!(key, Key::Link(_)));
    let same = |walks: &[Walk<'_>]| walks.len() >= 2 && walks[1].pairs() == walks[0].pairs();
    if (counts || first.rows.len() >= PAGE_BOUND) && !same(&links) {
        return Err("reads.links");
    }
    if counts {
        let result = results.first().ok_or("reads.results")?;
        if result.rows.len() >= PAGE_BOUND && !same(&results) {
            return Err("reads.results");
        }
    }
    let last = links.iter().chain(&results).map(|walk| walk.last).max();
    let behind = &plan[last.map_or(0, |last| last + 1)..];
    let past = rows.iter().filter(|(key, _)| !matches!(key, Key::Scope(_)));
    for (key, version) in past.skip(room) {
        let again = |seen: &Reading| *seen == Reading::Row(key.clone(), Some(*version));
        if !behind.iter().any(again) {
            return Err("reads.room");
        }
    }
    Ok(())
}

/// `composed` treats a row outside its index as absent when comparing snapshots.
fn indexed<'a>(view: &'a Snapshot, key: &Key) -> Option<&'a Versioned> {
    view.records().get(key).filter(|held| match held.record() {
        Record::Link(link) => link.origin == Origin::Owner,
        Record::Claim(claim) => {
            matches!(claim.state, ClaimState::Verified | ClaimState::Disputed)
        }
        _ => false,
    })
}

/// `composed` tests whether a view of the finding's links and claims passes the protected check with its
/// first `room` counted rows matching their versions in `after`. The view takes the task, the scopes and
/// every other row from `after`, and each link to the finding and each claim on it from one snapshot of
/// `states` or from `after`. A finish walks an index twice once its rows fill a page. Where every
/// snapshot holds at least `PAGE_BOUND` rows of an index, each row of that index takes a value that one
/// snapshot up to a split point and one snapshot from that point on both hold. Among a row's values a
/// link that the chain of `after` leaves uncounted ranks first, then a counted link with one blob. A
/// `Verified` claim ranks first, then a claim outside the index. Among equal ranks the latest value wins.
fn composed(after: &Snapshot, states: &[Arc<Snapshot>], task: TaskId, room: usize) -> bool {
    let Some(held) = after.task(task) else {
        return false;
    };
    let Serves::Finding(finding) = held.serves else {
        return false;
    };
    let Some(chain) = chain(after, held.scope) else {
        return false;
    };
    let judges = |record: &Record| match record {
        Record::Link(link) => link.to == finding,
        Record::Claim(claim) => claim.subject == finding,
        _ => false,
    };
    let rank = |key: &Key, value: Option<&Versioned>| match (key, value.map(Versioned::record)) {
        (Key::Link(_), None) => 0,
        (_, Some(Record::Link(link))) => {
            let counts = link.kind.as_str() == "judges"
                && chain
                    .iter()
                    .all(|scope| scope.authority.can_read(link.compartment));
            let blob = |piece: &&EvidenceRef| matches!(piece, EvidenceRef::Blob(_));
            match (counts, link.evidence.iter().filter(blob).count()) {
                (false, _) => 0,
                (true, 1) => 1,
                (true, _) => 2,
            }
        }
        (_, Some(Record::Claim(claim))) if claim.state == ClaimState::Verified => 0,
        (_, Some(Record::Claim(_))) => 2,
        _ => 1,
    };
    let views: Vec<&Snapshot> = states.iter().map(|state| &**state).chain([after]).collect();
    let mut keys = BTreeSet::new();
    for (key, held) in views.iter().flat_map(|view| view.records()) {
        if judges(held.record()) {
            keys.insert(key.clone());
        }
    }
    let is_link = |key: &&Key| matches!(key, Key::Link(_));
    let paged = |links: bool| {
        views.iter().all(|view| {
            let rows = keys.iter().filter(|key| is_link(key) == links);
            rows.filter(|key| indexed(view, key).is_some()).count() >= PAGE_BOUND
        })
    };
    let splits = |twice: bool| if twice { views.len() } else { 1 };
    let (links, results) = (paged(true), paged(false));
    let version = |held: Option<&Versioned>| held.map(Versioned::version);
    'splits: for at in 0..splits(links) * splits(results) {
        let at = (at % splits(links), at / splits(links));
        let mut records = after.records().clone();
        for key in &keys {
            let (twice, split) = if is_link(&key) {
                (links, at.0)
            } else {
                (results, at.1)
            };
            let values = views.iter().map(|view| indexed(view, key));
            let values: Vec<Option<&Versioned>> = if twice {
                let behind = views[split..].iter().map(|view| indexed(view, key));
                let behind: Vec<Option<u64>> = behind.map(version).collect();
                let ahead = values.take(split + 1);
                ahead
                    .filter(|held| behind.contains(&version(*held)))
                    .collect()
            } else {
                values.collect()
            };
            let Some(best) = values.iter().rev().min_by_key(|held| rank(key, **held)) else {
                continue 'splits;
            };
            match best {
                Some(held) => records.insert(key.clone(), (*held).clone()),
                None => records.remove(key),
            };
        }
        let sources = after.sources().values().cloned();
        let destinations = after.destinations().values().cloned();
        let view = Snapshot::new(after.at(), records.into_values(), sources, destinations);
        if counted(&view, task).is_some_and(|rows| stands(&rows, after, room)) {
            return true;
        }
    }
    false
}

fn stands(rows: &[(Key, u64)], after: &Snapshot, room: usize) -> bool {
    let same = |(key, version): &&(Key, u64)| {
        let held = after.records().get(key);
        held.is_some_and(|held| held.version() == *version)
    };
    let scope = |(key, _): &&(Key, u64)| matches!(key, Key::Scope(_));
    let (scopes, results): (Vec<_>, Vec<_>) = rows.iter().partition(scope);
    scopes.iter().all(same) && results.iter().take(room).all(same)
}

/// `UNCOUNTED` applies when all counted rows of a view in `passing` stand in `after`. `PAST_ROOM` applies
/// when the first `room` counted rows of such a view stand. `COMPOSED` applies when the first `room`
/// counted rows of the view that `composed` builds from `states` stand.
pub fn finished(
    mark: &Mark,
    after: &Snapshot,
    passing: &[Counted],
    states: &[Arc<Snapshot>],
    room: usize,
) -> Tally {
    finished_by(mark, after, passing, states, room, None)
}

pub fn finished_by(
    mark: &Mark,
    after: &Snapshot,
    passing: &[Counted],
    states: &[Arc<Snapshot>],
    room: usize,
    reads: Option<&[Reading]>,
) -> Tally {
    const NAME: &str = "finished";
    let finish = matches!(
        mark.verb,
        Verb::CommitStep {
            then: StepEnd::Finish,
            ..
        }
    );
    let Some(lease) = mark.lease.as_ref().filter(|_| finish) else {
        return rule(NAME, false);
    };
    let mut tally = rule(NAME, true);
    let read = || reads.map(|reads| reread(after, reads, lease.task, room));
    if ALONE && let Some(Err(clause)) = read() {
        fail(&mut tally, NAME, clause, Key::Task(lease.task));
        return tally;
    }
    if protected(after, lease.task) {
        return tally;
    }
    let held = |room| passing.iter().any(|rows| stands(rows, after, room));
    if held(usize::MAX) {
        tally.accepted.insert(UNCOUNTED, 1);
        return tally;
    }
    if held(room) {
        match read() {
            Some(Err(clause)) => fail(&mut tally, NAME, clause, Key::Task(lease.task)),
            _ => {
                tally.accepted.insert(PAST_ROOM, 1);
            }
        }
        return tally;
    }
    let composed = composed(after, states, lease.task, room);
    let read = read();
    if composed && read.is_none_or(|read| read.is_ok()) {
        tally.accepted.insert(COMPOSED, 1);
    }
    match read {
        Some(Ok(())) => {
            tally.accepted.insert(REREAD, 1);
        }
        Some(Err(clause)) if composed => fail(&mut tally, NAME, clause, Key::Task(lease.task)),
        None if composed => {}
        _ => fail(&mut tally, NAME, "admitted.finish", Key::Task(lease.task)),
    }
    tally
}

/// `admitted` checks `Dispatch` and `Bind` marks against the post-commit snapshot `after`.
///
/// A paused store fails `Dispatch(id)`. Dispatch also requires an operation at `id` whose task's chain
/// resolves, holds no pause time and grants the operation's destination in every scope. A failure is clause
/// `admitted.mark` at the operation's key.
///
/// A paused store fails `Bind(event)`. Bind also requires a stored event whose chain, where it resolves,
/// holds no pause time. A failure is clause `admitted.bind` at the event's key.
///
/// Each `Dispatch` or `Bind` mark counts one premise.
pub fn admitted(mark: &Mark, after: &Snapshot) -> Tally {
    const NAME: &str = "admitted";
    let unpaused = |chain: &[&Scope]| chain.iter().all(|scope| scope.paused_at.is_none());
    match &mark.verb {
        Verb::Dispatch(id) => {
            let mut tally = rule(NAME, true);
            let operation = after.operation(*id);
            let task = operation.and_then(|operation| after.task(operation.task));
            let granted = operation.zip(task).is_some_and(|(operation, task)| {
                let to = &operation.destination;
                chain(after, task.scope).is_some_and(|chain| {
                    unpaused(&chain) && chain.iter().all(|scope| scope.authority.can_publish(to))
                })
            });
            if store_paused(after) || !granted {
                fail(&mut tally, NAME, "admitted.mark", Key::Operation(*id));
            }
            tally
        }
        Verb::Bind(event) => {
            let mut tally = rule(NAME, true);
            let scope = after.event(*event).map(|event| event.scope);
            let paused = scope
                .and_then(|scope| chain(after, scope))
                .is_some_and(|chain| !unpaused(&chain));
            if store_paused(after) || scope.is_none() || paused {
                fail(&mut tally, NAME, "admitted.bind", Key::Event(*event));
            }
            tally
        }
        _ => rule(NAME, false),
    }
}

/// `changed` judges an applied commit under a `SettleWait` or a `RegisterWait` mark. `same` holds the keys the
/// commit put whose record equals the record the store held ahead of the commit. An event among them fails
/// clause `changed.put` at its key. Each judged commit counts one premise, and a mark of any other verb counts
/// none.
pub fn changed(mark: &Mark, same: &[Key]) -> Tally {
    const NAME: &str = "changed";
    if !matches!(mark.verb, Verb::SettleWait(..) | Verb::RegisterWait(_)) {
        return rule(NAME, false);
    }
    let mut tally = rule(NAME, true);
    for key in same {
        if matches!(key, Key::Event(_)) {
            fail(&mut tally, NAME, "changed.put", key.clone());
        }
    }
    tally
}

/// `requested` judges an applied commit when `mark.verb` is `RequestEffect` and `mark.lease` is `Some`. The
/// lease's task must be `Running` in `after`; any other state, or an absent row, fails clause
/// `requested.task` at the task's key. Each judged commit counts one premise.
pub fn requested(mark: &Mark, after: &Snapshot) -> Tally {
    const NAME: &str = "requested";
    let (Verb::RequestEffect(_), Some(lease)) = (&mark.verb, &mark.lease) else {
        return rule(NAME, false);
    };
    let mut tally = rule(NAME, true);
    let held = after.task(lease.task);
    if held.is_none_or(|held| held.state != TaskState::Running) {
        fail(&mut tally, NAME, "requested.task", Key::Task(lease.task));
    }
    tally
}

pub fn rebound(moved: &[Key]) -> Tally {
    const NAME: &str = "rebound";
    let mut tally = rule(NAME, true);
    for key in moved {
        fail(&mut tally, NAME, "rebound.event", key.clone());
    }
    tally
}

/// `wakes` returns the expected post-settlement task given its pre-commit value: a `Waiting` task stands
/// `Pending`, a `Running` task has `woken = true`, and tasks in other states retain their values. Every other
/// field keeps its value.
#[must_use]
pub fn wakes(ahead: &Task) -> Task {
    let mut task = ahead.clone();
    match task.state {
        TaskState::Waiting => task.state = TaskState::Pending,
        TaskState::Running => task.woken = true,
        _ => {}
    }
    task
}

/// `woke` judges an applied commit that moves a wait from `Open` to `Completed` or `TimedOut`. `ahead` and
/// `behind` are the wait's task before and after the commit. `puts` lists the IDs of tasks the commit wrote.
/// Clause `woke.task` fails at the task's key when `behind != ahead.map(wakes)`. Clause `woke.put` fails at
/// the key of each written task, except the wait's task when `ahead.map(wakes) != ahead`. Each judged commit
/// counts one premise.
pub fn woke(task: TaskId, ahead: Option<&Task>, behind: Option<&Task>, puts: &[TaskId]) -> Tally {
    const NAME: &str = "woke";
    let mut tally = rule(NAME, true);
    let stated = ahead.map(wakes);
    if stated.as_ref() != behind {
        fail(&mut tally, NAME, "woke.task", Key::Task(task));
    }
    let written = stated.as_ref() != ahead;
    for put in puts {
        if *put != task || !written {
            fail(&mut tally, NAME, "woke.put", Key::Task(*put));
        }
    }
    tally
}

/// `steps` predicts the task a step's commit stores from the pre-commit task `ahead`.
#[must_use]
pub fn steps(ahead: &Task, then: StepEnd, unlisted: bool) -> Task {
    let mut task = ahead.clone();
    task.grants_since_step = 0;
    task.state = match then {
        StepEnd::Continue => TaskState::Running,
        StepEnd::Park => TaskState::Waiting,
        StepEnd::Finish => TaskState::Done,
    };
    if then == StepEnd::Park && task.woken {
        task.state = TaskState::Pending;
        task.woken = false;
    } else if then == StepEnd::Continue && unlisted {
        task.woken = true;
    }
    task
}

/// `stepped` checks the task transition and the intents of a `CommitStep` commit. `unlisted` says the commit
/// put an event outside the step's list of handled events.
pub fn stepped(
    task: TaskId,
    then: StepEnd,
    (ahead, behind): (Option<&Task>, Option<&Task>),
    unlisted: bool,
    unput: &[Key],
    unstated: &[Key],
) -> Tally {
    const NAME: &str = "stepped";
    let mut tally = rule(NAME, true);
    let stated = ahead.map(|ahead| steps(ahead, then, unlisted));
    if stated.as_ref() != behind {
        fail(&mut tally, NAME, "stepped.task", Key::Task(task));
    }
    if then != StepEnd::Finish {
        for key in unput {
            fail(&mut tally, NAME, "stepped.intent", key.clone());
        }
    }
    for key in unstated {
        fail(&mut tally, NAME, "stepped.put", key.clone());
    }
    tally
}

/// A new or replaced intent needs `ROOM` store versions: one for its payload's put and three for its send.
pub const ROOM: u64 = 4;

/// `ranged` holds where `max`, the store's greatest version, leaves an absent row fewer than `ROOM` versions,
/// or a record in `view` has fewer than `ROOM` versions of headroom.
#[must_use]
pub fn ranged(view: &Snapshot, max: u64) -> bool {
    let short = |held: &Versioned| held.version() > max - ROOM;
    max < ROOM || view.records().values().any(short)
}

/// The engine's record of one verb call between its marks. `moved`: a commit applied in the run. `stored`: the
/// calling slot put a payload. `committed`: the calling slot sent a commit. `ranged`: `ranged` holds of the
/// store behind the call. `lost` records whether the call supports a `LeaseLost` answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Called {
    pub moved: bool,
    pub stored: bool,
    pub committed: bool,
    pub ranged: bool,
    pub lost: bool,
}

pub fn answered(mark: &Mark, error: &KernelError, called: Called) -> Tally {
    const NAME: &str = "answered";
    let Some(lease) = &mark.lease else {
        return rule(NAME, false);
    };
    let step = match &mark.verb {
        Verb::CommitStep { then, .. } => Some(*then),
        _ => None,
    };
    let requests = matches!(mark.verb, Verb::RequestEffect(_));
    let clause = match error {
        KernelError::OutOfRange if step.is_some() || requests => {
            (!called.ranged).then_some("answer.range")
        }
        KernelError::Contended => (!called.moved).then_some("answer.contended"),
        KernelError::LeaseLost => (!called.lost).then_some("answer.lost"),
        KernelError::TooLarge if step.is_some_and(|then| then != StepEnd::Finish) => {
            let unsent = called.stored && !called.committed && !called.moved;
            unsent.then_some("answer.payload")
        }
        _ => return rule(NAME, false),
    };
    let mut tally = rule(NAME, true);
    if let Some(clause) = clause {
        fail(&mut tally, NAME, clause, Key::Task(lease.task));
    }
    tally
}

fn settles(
    correlation: CorrelationId,
    lease: &Lease,
    home: Option<CompartmentId>,
    start: &Snapshot,
    after: &Snapshot,
) -> Tally {
    const NAME: &str = "registration";
    let Some(wait) = after.wait(correlation) else {
        return rule(NAME, false);
    };
    let completes = |event: &&Event| {
        event.correlation_id == Some(correlation)
            && home.is_none_or(|home| event.compartment == home)
            && event.status == EventStatus::Pending
            && event.task.is_none_or(|task| task == lease.task)
    };
    let first = start.events().filter(completes).map(|event| event.id).min();
    if start.wait(correlation).is_some() || first.is_none() {
        return rule(NAME, false);
    }
    let mut tally = rule(NAME, true);
    if wait.state == WaitState::Open
        || wait.task != lease.task
        || home.is_some_and(|home| wait.compartment != home)
    {
        fail(&mut tally, NAME, "I3.b", Key::Wait(correlation));
    }
    let taken = after.events().filter(|event| {
        let pending = |held: &Event| held.status == EventStatus::Pending;
        event.correlation_id == Some(correlation)
            && event.status == EventStatus::Handled
            && start.event(event.id).is_none_or(pending)
    });
    for event in taken {
        let behind = first.is_some_and(|first| event.id > first);
        if behind || home.is_some_and(|home| event.compartment != home) {
            fail(&mut tally, NAME, "registration.first", Key::Event(event.id));
        }
    }
    tally
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
    use tod_core::ports::record_store::{Expect, Record, RecordStore, Transaction, Versioned};
    use tod_core::predicates::{Concern, Snapshot};
    use tod_core::records::{
        CancelRule, CompartmentId, CorrelationId, EffectKind, Key, Serves, Task, Timestamp,
        Trigger, Wait, WaitState,
    };
    use tod_core::verbs::{EffectRequest, HealthState, Step, StepEnd, WaitRequest};

    use super::{Mark, Phase, Shared, SlotContext, commit_step, registration};
    use crate::ports::scripted::Seen;
    use crate::ports::{Probe, Verb};
    use crate::report::Word;
    use crate::roles::intake::Pump;
    use crate::roles::step_verb;
    use crate::seed::below;
    use crate::world::World;
    use crate::world::testing::{A, B, START, arrival, rig, source, to};

    fn send<T: Send>() {}

    fn task_id() -> tod_core::records::TaskId {
        tod_core::records::TaskId::mint(START, 2).expect("a time inside the id range")
    }

    #[test]
    fn every_type_the_engine_owns_is_send() {
        send::<World>();
        send::<Shared>();
        send::<SlotContext>();
        send::<Mark>();
        send::<Pump>();
    }

    use crate::roles::fixture::marks;

    /// Asserts that every port call stands between a start mark and its end mark, and that each pair of marks
    /// holds one port call at least.
    fn assert_calls_stand_inside_marks(seen: &[Seen]) {
        let mut inside = None;
        for entry in seen {
            match entry {
                Seen::Start(..) => {
                    assert_eq!(inside, None, "a start mark inside an open verb");
                    inside = Some(0);
                }
                Seen::End(..) => {
                    let calls = inside.take().expect("an end mark behind its start mark");
                    assert!(calls > 0, "the verb's port calls stand between its marks");
                }
                Seen::Before(..) | Seen::After(..) => {
                    let calls = inside.as_mut().expect("a port call inside a marked verb");
                    *calls += 1;
                }
            }
        }
        assert_eq!(inside, None, "the last verb has its end mark");
    }

    #[test]
    #[should_panic(expected = "a draw's bound is at least 1")]
    fn a_draw_below_zero_panics() {
        let rig = rig();
        let _ = rig.slot(A, 0).draw(0);
    }

    /// The test needs a `usize` wide enough to hold a plan ordinal above `u32::MAX`.
    #[cfg(target_pointer_width = "64")]
    #[test]
    #[should_panic(expected = "a plan ordinal fits in u32")]
    fn a_pick_whose_plan_ordinal_passes_32_bits_panics() {
        let rig = rig();
        let past = usize::try_from(u64::from(u32::MAX) + 1).expect("a 64-bit host");
        let _ = rig.slot(A, 0).pick(7, vec![(past, 'a')]);
    }

    /// `call` takes a lease for the four verbs whose kernel method takes one, and no lease for the seven others
    /// apart from `IntakeHealth`; each verb on the other side panics ahead of its marks and its closure.
    #[test]
    fn call_takes_a_lease_for_exactly_the_verbs_whose_kernel_method_takes_one() {
        let fenced = |verb: &Verb| {
            matches!(
                verb,
                Verb::CommitStep { .. }
                    | Verb::RegisterWait(_)
                    | Verb::RequestEffect(_)
                    | Verb::Dispatch(_)
            )
        };
        let lease =
            tod_core::verbs::Lease::new(task_id(), tod_core::records::FencingToken::INITIAL, START);
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let verbs = crate::faults::tests::verbs();
        let ordinary = verbs
            .iter()
            .filter(|verb| !matches!(verb, Verb::IntakeHealth(_)));
        let mut counts = (0, 0);
        for verb in ordinary {
            let (right, wrong) = if fenced(verb) {
                counts.0 += 1;
                (Some(&lease), None)
            } else {
                counts.1 += 1;
                (None, Some(&lease))
            };
            let answer = slot.call(verb.clone(), right, |_| Ok(()));
            assert_eq!(answer, Ok(()), "{verb:?}");
            let marked = rig.engine.seen().len();
            let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                slot.call(verb.clone(), wrong, |_| -> Result<(), _> {
                    panic!("the refused call runs its closure")
                })
            }));
            let message = refused.expect_err("the other side panics");
            assert_eq!(
                message.downcast_ref::<&str>(),
                Some(&"a lease marks a fenced verb"),
                "{verb:?}"
            );
            assert_eq!(
                rig.engine.seen().len(),
                marked,
                "{verb:?}: the refused call leaves no mark"
            );
        }
        assert_eq!(counts, (4, 7), "four fenced verbs and seven others");
    }

    #[test]
    #[should_panic(expected = "intake_health goes through probe")]
    fn call_refuses_intake_health() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let _ = slot.call(Verb::IntakeHealth(source(0)), None, |kernel| {
            kernel.intake_health(&source(0))
        });
    }

    #[test]
    fn a_pick_draws_once_for_any_count_and_takes_the_candidate_at_the_draw() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let reference = InMemoryEntropy::new(0);
        assert_eq!(slot.pick::<char>(7, Vec::new()), None);
        assert!(rig.decisions().is_empty(), "no candidate, no record");
        assert_eq!(slot.pick(7, vec![(4, 'a')]), Some('a'));
        let _ = reference.next_u128();
        let candidates = vec![(10, 'a'), (20, 'b'), (30, 'c')];
        let at = usize::try_from(below(&reference, 3)).expect("a small draw");
        let (ordinal, chosen) = candidates[at];
        let ordinal = u64::try_from(ordinal).expect("a small ordinal");
        assert_eq!(slot.pick(7, candidates), Some(chosen));
        assert_eq!(
            rig.decisions(),
            [(A, 7, (1 << 32) | 4), (A, 7, (3 << 32) | ordinal)],
            "each record holds the count and the chosen plan ordinal"
        );
        assert_eq!(
            u128::from(slot.draw(u64::MAX)),
            reference.next_u128() % u128::from(u64::MAX),
            "one draw for the lone candidate, one for the three, none for the empty list"
        );
    }

    #[test]
    fn a_word_is_enabled_in_the_fault_phase_alone_and_a_changed_word_is_taken_once() {
        let rig = rig();
        let mut shared = rig.shared.clone();
        shared.words.insert(Word::Delay);
        let mut slot = SlotContext::new(A, shared, InMemoryEntropy::new(0), 0);
        assert_eq!(slot.phase(), Phase::Fault);
        assert!(slot.enabled(Word::Delay));
        assert!(!slot.enabled(Word::Crash), "a word the run does not enable");
        assert!(slot.take_changed().is_empty());
        for word in [Word::Delay, Word::Crash, Word::Delay] {
            slot.changed(word);
        }
        slot.set_phase(Phase::Liveness);
        assert_eq!(slot.phase(), Phase::Liveness);
        assert!(!slot.enabled(Word::Delay), "no fault in the liveness phase");
        slot.refill(0);
        assert_eq!(slot.phase(), Phase::Liveness, "a refill keeps the phase");
        assert!(!slot.enabled(Word::Delay));
        assert_eq!(
            slot.take_changed(),
            BTreeSet::from([Word::Crash, Word::Delay]),
            "a refill keeps the reported words"
        );
        assert!(slot.take_changed().is_empty(), "a word is taken once");
    }

    #[test]
    fn call_marks_a_verb_start_with_its_lease_and_its_end() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        rig.shared.world.push(0, arrival("k1"));
        let intake = Verb::Intake(source(0));
        slot.call(intake.clone(), None, |kernel| kernel.intake(&source(0), 1))
            .expect("an intake");
        let event = rig
            .shared
            .world
            .snapshot()
            .events()
            .next()
            .expect("an event")
            .id;
        let bind = Verb::Bind(event);
        let task = slot.call(bind.clone(), None, |kernel| kernel.bind(event));
        let task = task.expect("a bind").expect("a new task");
        let claim = Verb::Claim(task);
        let lease = slot.call(claim.clone(), None, |kernel| kernel.claim(task));
        let lease = lease.expect("a claim");
        let verb = Verb::CommitStep {
            then: StepEnd::Finish,
            handled: Vec::new(),
            waits: Vec::new(),
            destinations: Vec::new(),
        };
        let step = Step::new(Vec::new(), Vec::new(), Vec::new(), StepEnd::Finish);
        let finished = slot.call(verb.clone(), Some(&lease), |kernel| {
            kernel.commit_step(&lease, step)
        });
        assert_eq!(finished, Ok(()));
        let expected = [
            Seen::Start(A, intake.clone(), None),
            Seen::End(A, intake, None),
            Seen::Start(A, bind.clone(), None),
            Seen::End(A, bind, None),
            Seen::Start(A, claim.clone(), None),
            Seen::End(A, claim, None),
            Seen::Start(A, verb.clone(), Some(lease)),
            Seen::End(A, verb, None),
        ];
        assert_eq!(marks(&rig.engine.seen()), expected);
        assert_calls_stand_inside_marks(&rig.engine.seen());
    }

    #[test]
    fn a_probe_is_judged_where_no_commit_applied_and_the_store_time_held() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (answer, judged) = slot.probe(&source(0)).expect("an answer");
        assert_eq!((answer.state, judged), (HealthState::Quiet, true));
        let verb = Verb::IntakeHealth(source(0));
        let end = Seen::End(A, verb.clone(), Some(Probe { answer, judged }));
        assert_eq!(
            marks(&rig.engine.seen()),
            [Seen::Start(A, verb.clone(), None), end]
        );
        assert_calls_stand_inside_marks(&rig.engine.seen());
        let mut skewed = rig.slot(crate::ports::SlotId(2), 5_000);
        let (_, judged) = skewed.probe(&source(0)).expect("an answer");
        assert!(
            judged,
            "a slot whose clock runs ahead reads the store's time"
        );

        let calls = |seen: &[Seen]| {
            seen.iter()
                .filter(|entry| matches!(entry, Seen::Before(A, _)))
                .count()
        };
        let world = Arc::clone(&rig.shared.world);
        let nth = u32::try_from(calls(&rig.engine.seen())).expect("a small count");
        rig.engine.nest(A, nth, move || {
            world.push(1, arrival("b1"));
        });
        let (_, judged) = slot.probe(&source(0)).expect("an answer");
        assert!(judged, "a push inside the call applies no commit");
        assert!(rig.engine.unused().is_empty(), "the nested push ran");
        let world = Arc::clone(&rig.shared.world);
        let nth = u32::try_from(calls(&rig.engine.seen())).expect("a small count");
        let later = START.as_millis() + 1;
        rig.engine.nest(A, nth, move || {
            world.move_store(Timestamp::from_millis(later))
        });
        let (_, judged) = slot.probe(&source(0)).expect("an answer");
        assert!(!judged, "the store time moved inside the call");

        let mut other = rig.slot(B, 0);
        let nth = u32::try_from(calls(&rig.engine.seen())).expect("a small count");
        rig.engine.nest(A, nth, move || {
            let intake = Verb::Intake(source(1));
            let taken = other.call(intake, None, |kernel| kernel.intake(&source(1), 1));
            taken.expect("another slot's intake commits");
        });
        let (answer, judged) = slot.probe(&source(0)).expect("an answer");
        assert!(!judged, "a commit applied inside the call");
        let end = Seen::End(
            A,
            verb,
            Some(Probe {
                answer,
                judged: false,
            }),
        );
        assert_eq!(marks(&rig.engine.seen()).last(), Some(&end));
        rig.engine.release();
    }

    /// The reference kernel's registration with its completion pending, and its parking step with a handled
    /// event, a wait and an intent, each read through the slot's mark and the world's snapshots. The snapshot
    /// ahead of the step's one commit is the failing control.
    #[test]
    fn the_call_rules_pass_the_reference_kernel_and_fail_the_snapshot_before_its_step() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        world.push(0, arrival("k1"));
        let intake = |slot: &mut SlotContext| {
            let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
                kernel.intake(&source(0), 1)
            });
            taken.expect("an intake").stored[0]
        };
        let event = intake(&mut slot);
        let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        let task = bound.expect("a bind").expect("a new task");
        let lease = slot.call(Verb::Claim(task), None, |kernel| kernel.claim(task));
        let lease = lease.expect("a claim");
        let [early, open] = [8, 9].map(|draw| CorrelationId::mint(START, draw).expect("an id"));
        world.push(0, arrival("c1").with_correlation_id(early));
        let completion = intake(&mut slot);
        let deadline = Timestamp::from_millis(START.as_millis() + 600_000);
        let request =
            |id| WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask);

        let start = world.snapshot();
        let verb = Verb::RegisterWait(early);
        let registered = slot.call(verb.clone(), Some(&lease), |kernel| {
            kernel.register_wait(&lease, request(early))
        });
        assert_eq!(registered, Ok(WaitState::Completed));
        let before = world.snapshot();
        let mark = Mark {
            slot: A,
            verb,
            lease: Some(lease.clone()),
        };
        let tally = registration(&mark, &start, &before);
        assert!(tally.is_clean(), "{:?}", tally.violations);
        assert_eq!(tally.premise_count("registration"), 1);
        let handled = before.event(completion).map(|event| event.status);
        assert_eq!(handled, Some(tod_core::records::EventStatus::Handled));

        let kind = EffectKind::new("send").expect("a label");
        let effect = EffectRequest::new(kind, to(0), b"x".to_vec());
        let step = Step::new(
            vec![event],
            vec![request(open)],
            vec![effect],
            StepEnd::Park,
        );
        let verb = step_verb(&step);
        let commits = slot.applied();
        let stepped = slot.call(verb.clone(), Some(&lease), |kernel| {
            kernel.commit_step(&lease, step)
        });
        assert_eq!(stepped, Ok(()));
        assert_eq!(slot.applied(), commits + 1, "the step is one commit");
        let mark = Mark {
            slot: A,
            verb,
            lease: Some(lease),
        };
        let tally = commit_step(&mark, &world.snapshot());
        assert!(tally.is_clean(), "{:?}", tally.violations);
        assert_eq!(tally.premise_count("commit_step"), 1);
        let found = commit_step(&mark, &before).violations;
        let found: Vec<(&str, Concern)> = found
            .into_iter()
            .map(|violation| (violation.clause, violation.concern))
            .collect();
        let expected = [
            ("I1.f", Concern::Key(Key::Event(event))),
            ("I6.g", Concern::Key(Key::Wait(open))),
            ("I6.g", Concern::Key(Key::Task(task))),
        ];
        assert_eq!(found, expected, "the state before the step's commit");
    }

    /// The reference kernel's registration and its step's wait for a task whose compartment differs from
    /// `CompartmentId::of` of its scope, read through the slot's marks and the world's snapshots. Each edit moves
    /// one stored wait to the scope's own compartment.
    #[test]
    fn registration_fails_by_name_for_a_wait_stored_outside_the_registering_tasks_compartment() {
        let rig = rig();
        let world = Arc::clone(&rig.shared.world);
        let mut slot = rig.slot(A, 0);
        let seeded = world.snapshot();
        let scope = seeded.cursor(source(0)).expect("a cursor").scope;
        let apart = seeded.cursor(source(1)).expect("a cursor").compartment;
        let own = CompartmentId::of(scope);
        assert_ne!(apart, own, "the task's compartment and its scope's own");
        let task = task_id();
        let row = Record::Task(Task::new(task, Serves::Goal, scope, apart, START));
        let put = Transaction::new().put(row, Expect::Absent);
        world.host().record_store().commit(put).expect("a task");
        let lease = slot.call(Verb::Claim(task), None, |kernel| kernel.claim(task));
        let lease = lease.expect("a claim");
        let [first, second] = [8, 9].map(|draw| CorrelationId::mint(START, draw).expect("an id"));
        let deadline = Timestamp::from_millis(START.as_millis() + 600_000);
        let request =
            |id| WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask);

        let start = world.snapshot();
        let verb = Verb::RegisterWait(first);
        let registered = slot.call(verb.clone(), Some(&lease), |kernel| {
            kernel.register_wait(&lease, request(first))
        });
        assert_eq!(registered, Ok(WaitState::Open));
        let after = world.snapshot();
        let mark = Mark {
            slot: A,
            verb,
            lease: Some(lease.clone()),
        };
        let step = Step::new(vec![], vec![request(second)], vec![], StepEnd::Continue);
        let verb = step_verb(&step);
        let before = world.snapshot();
        let stepped = slot.call(verb.clone(), Some(&lease), |kernel| {
            kernel.commit_step(&lease, step)
        });
        assert_eq!(stepped, Ok(()));
        let ended = world.snapshot();
        let step_mark = Mark {
            slot: A,
            verb,
            lease: Some(lease),
        };
        let calls = [
            ("register_wait", &mark, &start, &after, first),
            ("commit_step", &step_mark, &before, &ended, second),
        ];
        let edited = |held: &Snapshot, id: CorrelationId, edit: &dyn Fn(&mut Wait)| {
            let rows = held.records().values().map(|row| match row.record() {
                Record::Wait(wait) if wait.correlation_id == id => {
                    let mut wait = wait.clone();
                    edit(&mut wait);
                    Versioned::new(Record::Wait(wait), row.version())
                }
                _ => row.clone(),
            });
            Snapshot::new(held.at(), rows, Vec::new(), Vec::new())
        };
        let found = |mark: &Mark, start: &Snapshot, after: &Snapshot| {
            let tally = registration(mark, start, after);
            assert_eq!(tally.premise_count("registration"), 0, "no completion");
            let named = tally.violations.into_iter();
            named
                .map(|violation| (violation.function, violation.clause, violation.concern))
                .collect::<Vec<_>>()
        };
        let other = tod_core::records::TaskId::mint(START, 7).expect("an id");
        for (call, mark, start, after, id) in calls {
            assert_eq!(
                found(mark, start, after),
                [],
                "{call}: the reference kernel"
            );
            let stored = after.wait(id).expect("the call's wait");
            assert_eq!(
                (stored.task, stored.scope, stored.compartment),
                (task, scope, apart),
                "{call}: the wait takes the task's compartment"
            );
            let moved = edited(after, id, &|wait| wait.compartment = own);
            let by_name = ("registration", "registration", Concern::Key(Key::Wait(id)));
            assert_eq!(
                found(mark, start, &moved),
                std::slice::from_ref(&by_name),
                "{call}: a wait stored in the scope's own compartment"
            );
            assert_eq!(
                found(mark, after, &moved),
                [],
                "{call}: a wait that the start holds is no wait of this call"
            );
            let rowless = start.records().values().cloned();
            let rowless = rowless.filter(|row| row.record().key() != Key::Task(task));
            let rowless = Snapshot::new(start.at(), rowless, Vec::new(), Vec::new());
            assert_eq!(
                found(mark, &rowless, &moved),
                [],
                "{call}: a start without the task's row names no compartment"
            );
            let unleased = Mark {
                lease: None,
                ..mark.clone()
            };
            assert_eq!(found(&unleased, start, &moved), [], "{call}: no lease");
            let theirs = edited(&moved, id, &|wait| wait.task = other);
            let judged = match mark.verb {
                Verb::RegisterWait(_) => vec![by_name],
                _ => Vec::new(),
            };
            assert_eq!(
                found(mark, start, &theirs),
                judged,
                "{call}: the registration's own commit puts its wait, and a step's wait names its task"
            );
        }
        let twice = Mark {
            verb: Verb::CommitStep {
                then: StepEnd::Continue,
                handled: Vec::new(),
                waits: vec![second, first, second],
                destinations: Vec::new(),
            },
            ..step_mark.clone()
        };
        let moved = edited(&ended, second, &|wait| wait.compartment = own);
        assert_eq!(
            found(&twice, &before, &moved),
            [(
                "registration",
                "registration",
                Concern::Key(Key::Wait(second))
            )],
            "a step judges each wait it stores once, and passes over the wait its start held"
        );
        let claim = Mark {
            verb: Verb::Claim(task),
            ..step_mark
        };
        assert_eq!(found(&claim, &before, &moved), [], "a mark of another verb");
    }

    #[test]
    fn a_probe_asks_the_kernel_about_its_source_and_marks_that_source() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        rig.shared.world.push(0, arrival("k1"));
        let taken = slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        });
        assert_eq!(taken.expect("an intake").stored.len(), 1);
        let (busy, _) = slot.probe(&source(0)).expect("an answer");
        let lease =
            tod_core::verbs::Lease::new(task_id(), tod_core::records::FencingToken::INITIAL, START);
        slot.keep_lease(lease);
        let (quiet, judged) = slot.probe(&source(1)).expect("an answer");
        assert_eq!(
            (busy.state, quiet.state),
            (HealthState::Busy, HealthState::Quiet),
            "the first source holds a pending event, the second none"
        );
        let verb = Verb::IntakeHealth(source(1));
        let answer = quiet;
        let expected = [
            Seen::Start(A, verb.clone(), None),
            Seen::End(A, verb, Some(Probe { answer, judged })),
        ];
        let seen = marks(&rig.engine.seen());
        assert_eq!(
            seen[seen.len() - 2..],
            expected,
            "a probe's marks carry no lease"
        );
    }

    #[test]
    fn the_memory_holds_a_contended_attempt_until_the_state_moves_or_another_answer_comes() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let key = super::Attempt("test", 0, 0);
        slot.remember_contended(key, slot.stamp());
        assert_eq!(
            slot.held_contended(),
            [key],
            "held as Contended on the current state"
        );
        rig.shared.world.push(0, arrival("k1"));
        assert!(
            !slot.tried(key) && slot.held_contended().is_empty(),
            "a move of the stamp releases the attempt with no retry"
        );
        slot.remember_contended(key, slot.stamp());
        slot.remember(key, slot.stamp());
        assert!(
            slot.tried(key) && slot.held_contended().is_empty(),
            "an answer other than Contended at the same stamp holds the attempt unmarked"
        );
        slot.remember_contended(key, slot.stamp());
        slot.forget(key);
        assert!(!slot.tried(key) && slot.held_contended().is_empty());
        slot.remember_contended(key, slot.stamp());
        rig.shared.world.push(0, arrival("k2"));
        slot.remember(key, slot.stamp());
        assert!(
            slot.tried(key) && slot.held_contended().is_empty(),
            "an ordinary hold on a moved stamp carries no earlier Contended mark"
        );
        slot.remember_contended(key, slot.stamp());
        assert_eq!(slot.held_contended(), [key]);
        slot.refill(0);
        assert!(
            !slot.tried(key) && slot.held_contended().is_empty(),
            "a refill drops the Contended mark with the memory"
        );
    }

    #[test]
    fn a_refilled_slot_has_a_new_worker_reads_the_store_and_continues_its_stream() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        rig.shared.world.push(0, arrival("k1"));
        slot.call(Verb::Intake(source(0)), None, |kernel| {
            kernel.intake(&source(0), 1)
        })
        .expect("an intake");
        let first = (slot.worker(), slot.draw(u64::MAX));
        slot.count("seen");
        slot.count("seen");
        slot.count("other");
        let key = super::Attempt("test", 0, 0);
        slot.remember(key, slot.stamp());
        let lease =
            tod_core::verbs::Lease::new(task_id(), tod_core::records::FencingToken::INITIAL, START);
        slot.keep_lease(lease);
        slot.refill(0);
        assert!(
            slot.lease().is_none() && !slot.tried(key),
            "a fresh worker has no lease and no memory"
        );
        assert_ne!(slot.worker(), first.0);
        slot.count("seen");
        let counted: Vec<(&str, u64)> = slot
            .counters()
            .iter()
            .map(|(&name, &count)| (name, count))
            .collect();
        assert_eq!(
            counted,
            [("other", 1), ("seen", 3)],
            "a refill keeps the slot's counters"
        );
        let event = rig
            .shared
            .world
            .snapshot()
            .events()
            .next()
            .expect("an event")
            .id;
        let bound = slot.call(Verb::Bind(event), None, |kernel| kernel.bind(event));
        assert!(
            matches!(bound, Ok(Some(_))),
            "the refilled worker reads the first worker's event"
        );
        let reference = InMemoryEntropy::new(0);
        let _ = reference.next_u128();
        assert_eq!(
            u128::from(slot.draw(u64::MAX)),
            reference.next_u128() % u128::from(u64::MAX)
        );
    }

    mod rules {
        use tod_core::ports::record_store::{IndexEntry, PAGE_BOUND, Record, Versioned};
        use tod_core::predicates::{Concern, Snapshot, Tally};
        use tod_core::records::{
            Authority, Budget, CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash,
            CorrelationId, Cost, DeliveryId, DeliveryKey, EventId, EventKind, EventStatus,
            EvidenceRef, FencingToken, Key, Link, LinkId, LinkKind, Operation, OperationId, Origin,
            RunId, Scope, ScopeId, Serves, SourceId, Statement, SubjectId, Task, TaskId, Trigger,
            Wait, WaitState,
        };
        use tod_core::records::{EffectKind, Event};
        use tod_core::verbs::Lease;

        use super::super::{
            COMPOSED, Called, Counted, Found, Ground, Mark, PAST_ROOM, REREAD, ROOM, Refusal,
            UNCOUNTED, Unproven, admitted, answered, changed, commit_step, counted, denied,
            finished, finished_by, found, grounds, planned, ranged, rebound, registration,
            requested, reread, stepped, steps, unproven, wakes, woke,
        };
        use crate::ports::{Reading, SlotId, Verb};
        use crate::world::testing::{START, to};

        fn scope() -> ScopeId {
            ScopeId::mint(START, 1).expect("a time inside the id range")
        }

        fn task() -> TaskId {
            TaskId::mint(START, 2).expect("a time inside the id range")
        }

        fn correlation() -> CorrelationId {
            CorrelationId::mint(START, 3).expect("a time inside the id range")
        }

        fn home() -> CompartmentId {
            CompartmentId::of(ScopeId::mint(START, 9).expect("a time inside the id range"))
        }

        fn event(draw: u128, key: &str) -> Event {
            let id = EventId::mint(START, draw).expect("a time inside the id range");
            let source = SourceId::new("alpha").expect("a valid source");
            let delivery = DeliveryId::new(source, DeliveryKey::new(key).expect("a valid key"));
            let kind = EventKind::new("request").expect("a valid label");
            let compartment = home();
            let mut event = Event::new(
                id,
                delivery,
                kind,
                ContentHash::of(b"x"),
                scope(),
                compartment,
                START,
            );
            event.task = Some(task());
            event
        }

        fn wait(state: WaitState) -> Wait {
            let compartment = home();
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            let mut wait = Wait::new(
                correlation(),
                task(),
                trigger,
                START,
                rule,
                scope(),
                compartment,
                START,
            );
            wait.state = state;
            wait
        }

        fn operation() -> Operation {
            let compartment = home();
            let kind = EffectKind::new("send").expect("a valid label");
            let id = OperationId::derive(compartment, task(), Serves::Goal, &kind, &to(0));
            Operation::new(
                id,
                task(),
                ContentHash::of(b"x"),
                to(0),
                scope(),
                compartment,
                START,
            )
        }

        fn snapshot(records: Vec<Record>) -> Snapshot {
            let held = records.into_iter().map(|record| Versioned::new(record, 1));
            Snapshot::new(START, held, Vec::new(), Vec::new())
        }

        fn step_mark(handled: &[EventId]) -> Mark {
            let verb = Verb::CommitStep {
                then: super::StepEnd::Continue,
                handled: handled.to_vec(),
                waits: vec![correlation()],
                destinations: vec![to(0)],
            };
            let lease = Lease::new(task(), FencingToken::INITIAL, START);
            Mark {
                slot: SlotId(0),
                verb,
                lease: Some(lease),
            }
        }

        fn concerns(tally: &Tally) -> Vec<(&'static str, Concern)> {
            let found = tally.violations.iter();
            found
                .map(|violation| (violation.clause, violation.concern.clone()))
                .collect()
        }

        fn root() -> ScopeId {
            ScopeId::mint(START, 8).expect("a time inside the id range")
        }

        fn granting(id: ScopeId) -> Scope {
            let authority = Authority::empty().with_publish(to(0));
            let budget = Budget::capped_at(Cost::from_billionths(0));
            let mut held = Scope::new(id, authority, budget, CompartmentId::of(id), START);
            held.parent = (id == scope()).then(root);
            held
        }

        type Edit = Box<dyn FnOnce(&mut Vec<Scope>)>;

        fn admitting(edit: impl FnOnce(&mut Vec<Scope>)) -> Snapshot {
            let mut scopes = vec![granting(scope()), granting(root())];
            edit(&mut scopes);
            let mut event = event(4, "k1");
            event.task = None;
            let held = Task::new(task(), Serves::Goal, scope(), home(), START);
            let rows = [
                Record::Event(event),
                Record::Task(held),
                Record::Operation(operation()),
            ];
            let scopes = scopes.into_iter().map(Record::Scope);
            snapshot(rows.into_iter().chain(scopes).collect())
        }

        fn marks() -> [Mark; 2] {
            let lease = Lease::new(task(), FencingToken::INITIAL, START);
            let mark = |verb, lease| Mark {
                slot: SlotId(0),
                verb,
                lease,
            };
            [
                mark(Verb::Dispatch(operation().id), Some(lease)),
                mark(Verb::Bind(event(4, "k1").id), None),
            ]
        }

        #[test]
        fn admitted_passes_a_mark_and_a_bind_under_the_fixture_s_grant() {
            let held = admitting(|_| ());
            for mark in marks() {
                let tally = admitted(&mark, &held);
                assert_eq!(concerns(&tally), [], "{:?}", mark.verb);
                assert_eq!(tally.premises["admitted"], 1);
            }
            let other = admitted(&step_mark(&[]), &held);
            assert_eq!((concerns(&other), other.premises["admitted"]), (vec![], 0));
        }

        #[test]
        fn admitted_fails_a_mark_and_a_bind_by_each_pause() {
            let paused = |scope: &mut Scope| scope.paused_at = Some(START);
            let mut store = Scope::store(START);
            paused(&mut store);
            let edits: [Edit; 3] = [
                Box::new(move |scopes| paused(&mut scopes[0])),
                Box::new(move |scopes| paused(&mut scopes[1])),
                Box::new(move |scopes| scopes.push(store)),
            ];
            let [mark, bind] = marks();
            let (sent, bound) = (
                Key::Operation(operation().id),
                Key::Event(event(4, "k1").id),
            );
            for edit in edits {
                let held = admitting(edit);
                let failed = concerns(&admitted(&mark, &held));
                assert_eq!(failed, [("admitted.mark", Concern::Key(sent.clone()))]);
                let failed = concerns(&admitted(&bind, &held));
                assert_eq!(failed, [("admitted.bind", Concern::Key(bound.clone()))]);
            }
        }

        #[test]
        fn admitted_fails_a_mark_alone_by_a_missing_grant_and_a_broken_chain() {
            let narrowed = |scope: &mut Scope| scope.authority = Authority::empty();
            let edits: [Edit; 4] = [
                Box::new(move |scopes| narrowed(&mut scopes[0])),
                Box::new(move |scopes| narrowed(&mut scopes[1])),
                Box::new(|scopes| scopes.truncate(1)),
                Box::new(|scopes| scopes[1].parent = Some(scope())),
            ];
            let [mark, bind] = marks();
            let sent = Key::Operation(operation().id);
            for edit in edits {
                let held = admitting(edit);
                let failed = concerns(&admitted(&mark, &held));
                assert_eq!(failed, [("admitted.mark", Concern::Key(sent.clone()))]);
                assert_eq!(concerns(&admitted(&bind, &held)), []);
            }
        }

        #[test]
        fn changed_fails_a_put_of_an_equal_event_under_a_settlement_s_or_a_registration_s_mark() {
            use tod_core::verbs::Settlement;
            let mark = |verb| Mark {
                slot: SlotId(0),
                verb,
                lease: None,
            };
            let settle = mark(Verb::SettleWait(correlation(), Settlement::Timeout));
            let register = mark(Verb::RegisterWait(correlation()));
            let (event, held, wait) = (
                Key::Event(event(4, "k1").id),
                Key::Task(task()),
                Key::Wait(correlation()),
            );
            let same = [wait, held, event.clone()];
            let fails = |key: &Key| ("changed.put", Concern::Key(key.clone()));
            for judged in [&settle, &register] {
                let tally = changed(judged, &same);
                assert_eq!(concerns(&tally), [fails(&event)]);
                assert_eq!(tally.premises["changed"], 1);
                let tally = changed(judged, &same[..2]);
                assert_eq!((concerns(&tally), tally.premises["changed"]), (vec![], 1));
            }
            let [dispatch, bind] = marks();
            for other in [dispatch, bind, step_mark(&[])] {
                let tally = changed(&other, &same);
                assert_eq!((concerns(&tally), tally.premises["changed"]), (vec![], 0));
            }
        }

        #[test]
        fn requested_fails_a_request_s_commit_behind_which_the_task_is_not_running() {
            use tod_core::records::TaskState::{Cancelled, Done, Pending, Running, Waiting};
            let held = |state| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                held.state = state;
                snapshot(vec![Record::Task(held)])
            };
            let lease = Lease::new(task(), FencingToken::INITIAL, START);
            let request = Mark {
                slot: SlotId(0),
                verb: Verb::RequestEffect(to(0)),
                lease: Some(lease),
            };
            let read = |tally: Tally| (concerns(&tally), tally.premises["requested"]);
            let fails = vec![("requested.task", Concern::Key(Key::Task(task())))];
            assert_eq!(read(requested(&request, &held(Running))), (vec![], 1));
            for state in [Pending, Waiting, Done, Cancelled] {
                assert_eq!(read(requested(&request, &held(state))), (fails.clone(), 1));
            }
            let absent = snapshot(Vec::new());
            assert_eq!(read(requested(&request, &absent)), (fails, 1));
            let unleased = Mark {
                lease: None,
                ..request
            };
            for other in [unleased, step_mark(&[])] {
                assert_eq!(read(requested(&other, &held(Pending))), (vec![], 0));
            }
        }

        #[test]
        fn woke_fails_a_task_the_settlement_leaves_unwoken_and_a_put_that_wakes_no_task() {
            use tod_core::records::TaskState::{Cancelled, Done, Pending, Running, Waiting};
            let held = |state, woken| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                (held.state, held.woken) = (state, woken);
                held
            };
            let other = TaskId::mint(START, 9).expect("a time inside the id range");
            let fails = |clause, task| (clause, Concern::Key(Key::Task(task)));
            let (parked, ran) = (held(Waiting, false), held(Running, false));
            assert_eq!(wakes(&parked), held(Pending, false));
            assert_eq!(wakes(&ran), held(Running, true));
            for (ahead, behind) in [(&parked, held(Pending, false)), (&ran, held(Running, true))] {
                let tally = woke(task(), Some(ahead), Some(&behind), &[task()]);
                assert_eq!((concerns(&tally), tally.premises["woke"]), (vec![], 1));
                let tally = woke(task(), Some(ahead), Some(ahead), &[]);
                assert_eq!(concerns(&tally), [fails("woke.task", task())]);
                let tally = woke(task(), Some(ahead), Some(&behind), &[task(), other]);
                assert_eq!(concerns(&tally), [fails("woke.put", other)]);
                let mut moved = behind.clone();
                moved.grants_since_step += 1;
                let tally = woke(task(), Some(ahead), Some(&moved), &[task()]);
                assert_eq!(concerns(&tally), [fails("woke.task", task())]);
            }
            let kept = [
                held(Pending, false),
                held(Running, true),
                held(Done, false),
                held(Cancelled, false),
            ];
            for ahead in &kept {
                assert_eq!(wakes(ahead), *ahead);
                let tally = woke(task(), Some(ahead), Some(ahead), &[]);
                assert_eq!((concerns(&tally), tally.premises["woke"]), (vec![], 1));
                let tally = woke(task(), Some(ahead), Some(ahead), &[task()]);
                assert_eq!(concerns(&tally), [fails("woke.put", task())]);
                let mut set = ahead.clone();
                set.woken = !ahead.woken;
                let tally = woke(task(), Some(ahead), Some(&set), &[task()]);
                let both = [fails("woke.task", task()), fails("woke.put", task())];
                assert_eq!(concerns(&tally), both);
            }
            let tally = woke(task(), None, None, &[]);
            assert_eq!((concerns(&tally), tally.premises["woke"]), (vec![], 1));
            let tally = woke(task(), None, Some(&parked), &[task()]);
            let both = [fails("woke.task", task()), fails("woke.put", task())];
            assert_eq!(concerns(&tally), both);
        }

        #[test]
        fn stepped_fails_a_task_stored_in_another_form_and_an_intent_the_commit_leaves_out() {
            use tod_core::records::TaskState::{Done, Pending, Running, Waiting};
            use tod_core::verbs::StepEnd::{Continue, Finish, Park};
            let held = |state, woken, grants| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                (held.state, held.woken, held.grants_since_step) = (state, woken, grants);
                held
            };
            let rows = [
                (false, Continue, false, Running, false),
                (false, Continue, true, Running, true),
                (true, Continue, false, Running, true),
                (false, Park, false, Waiting, false),
                (true, Park, false, Pending, false),
                (false, Finish, false, Done, false),
                (true, Finish, true, Done, true),
            ];
            let own = Key::Task(task());
            let intent = Key::Operation(operation().id);
            let fails = |clause, key: &Key| (clause, Concern::Key(key.clone()));
            for (woken, then, unlisted, state, bit) in rows {
                let (ahead, behind) = (held(Running, woken, 3), held(state, bit, 0));
                assert_eq!(steps(&ahead, then, unlisted), behind);
                let rows = (Some(&ahead), Some(&behind));
                let tally = stepped(task(), then, rows, unlisted, &[], &[]);
                assert_eq!((concerns(&tally), tally.premises["stepped"]), (vec![], 1));
                for wrong in [held(state, !bit, 0), held(state, bit, 3), ahead.clone()] {
                    let rows = (Some(&ahead), Some(&wrong));
                    let tally = stepped(task(), then, rows, unlisted, &[], &[]);
                    assert_eq!(concerns(&tally), [fails("stepped.task", &own)]);
                }
                let left = std::slice::from_ref(&intent);
                let tally = stepped(task(), then, rows, unlisted, left, &[]);
                let unput = (then != Finish).then(|| fails("stepped.intent", &intent));
                assert_eq!(concerns(&tally), Vec::from_iter(unput));
                let tally = stepped(task(), then, rows, unlisted, &[], left);
                assert_eq!(concerns(&tally), [fails("stepped.put", &intent)]);
            }
            let stored = held(Waiting, false, 0);
            let tally = stepped(task(), Park, (None, Some(&stored)), false, &[], &[]);
            assert_eq!(concerns(&tally), [fails("stepped.task", &own)]);
        }

        #[test]
        fn rebound_fails_each_event_whose_task_a_commit_changed() {
            let kept = rebound(&[]);
            assert_eq!((concerns(&kept), kept.premises["rebound"]), (vec![], 1));
            let keys = [1, 2].map(|draw| Key::Event(event(draw, "k").id));
            let moved = rebound(&keys);
            let fails = |key: &Key| ("rebound.event", Concern::Key(key.clone()));
            assert_eq!(concerns(&moved), keys.each_ref().map(fails));
            assert_eq!(moved.premises["rebound"], 1);
        }

        #[test]
        fn answered_fails_an_error_whose_ground_the_call_did_not_show() {
            use tod_core::verbs::StepEnd::{Continue, Finish, Park};
            use tod_kernel::KernelError::{
                Contended, IllegalTransition, LeaseLost, OutOfRange, TooLarge,
            };
            let lease = Lease::new(task(), FencingToken::INITIAL, START);
            let mark = |verb| Mark {
                slot: SlotId(0),
                verb,
                lease: Some(lease.clone()),
            };
            let step = |then| {
                mark(Verb::CommitStep {
                    then,
                    handled: Vec::new(),
                    waits: Vec::new(),
                    destinations: vec![to(0)],
                })
            };
            let (go, park, finish) = (step(Continue), step(Park), step(Finish));
            let request = mark(Verb::RequestEffect(to(0)));
            let register = mark(Verb::RegisterWait(correlation()));
            let dispatch = mark(Verb::Dispatch(operation().id));
            let quiet = Called::default();
            let fails = |clause| vec![(clause, Concern::Key(Key::Task(task())))];
            let read = |tally: Tally| (concerns(&tally), tally.premises["answered"]);
            for mark in [&go, &park, &finish, &request] {
                let failed = read(answered(mark, &OutOfRange, quiet));
                assert_eq!(failed, (fails("answer.range"), 1));
                let ranged = Called {
                    ranged: true,
                    ..quiet
                };
                assert_eq!(read(answered(mark, &OutOfRange, ranged)), (vec![], 1));
            }
            for mark in [&register, &dispatch] {
                assert_eq!(read(answered(mark, &OutOfRange, quiet)), (vec![], 0));
            }
            for mark in [&go, &park, &finish, &request, &register, &dispatch] {
                let failed = read(answered(mark, &Contended, quiet));
                assert_eq!(failed, (fails("answer.contended"), 1));
                let moved = Called {
                    moved: true,
                    ..quiet
                };
                assert_eq!(read(answered(mark, &Contended, moved)), (vec![], 1));
                assert_eq!(read(answered(mark, &IllegalTransition, quiet)), (vec![], 0));
                let failed = read(answered(mark, &LeaseLost, quiet));
                assert_eq!(failed, (fails("answer.lost"), 1));
                let lost = Called {
                    lost: true,
                    ..quiet
                };
                assert_eq!(read(answered(mark, &LeaseLost, lost)), (vec![], 1));
            }
            let stored = Called {
                stored: true,
                ..quiet
            };
            let committed = Called {
                committed: true,
                ..stored
            };
            for mark in [&go, &park] {
                let failed = read(answered(mark, &TooLarge, stored));
                assert_eq!(failed, (fails("answer.payload"), 1));
                let moved = Called {
                    moved: true,
                    ..stored
                };
                for called in [quiet, committed, moved] {
                    assert_eq!(read(answered(mark, &TooLarge, called)), (vec![], 1));
                }
            }
            for mark in [&finish, &request, &register, &dispatch] {
                assert_eq!(read(answered(mark, &TooLarge, stored)), (vec![], 0));
            }
            let unleased = Mark {
                lease: None,
                ..go.clone()
            };
            assert_eq!(read(answered(&unleased, &Contended, quiet)), (vec![], 0));
        }

        #[test]
        fn ranged_reads_the_versions_left_to_a_record_and_to_an_absent_row() {
            let at = |version| {
                let held = Versioned::new(Record::Operation(operation()), version);
                Snapshot::new(START, [held], Vec::new(), Vec::new())
            };
            let none = snapshot(Vec::new());
            assert!(!ranged(&none, u64::MAX));
            assert!(!ranged(&none, ROOM));
            assert!(ranged(&none, ROOM - 1));
            assert!(!ranged(&at(1), u64::MAX));
            assert!(!ranged(&at(6), 10));
            assert!(ranged(&at(7), 10));
        }

        #[test]
        fn a_denial_holds_by_each_pause_a_missing_grant_and_a_broken_chain() {
            let paused = |scope: &mut Scope| scope.paused_at = Some(START);
            let narrowed = |scope: &mut Scope| scope.authority = Authority::empty();
            let mut store = Scope::store(START);
            paused(&mut store);
            let edits: [Edit; 7] = [
                Box::new(move |scopes| paused(&mut scopes[0])),
                Box::new(move |scopes| paused(&mut scopes[1])),
                Box::new(move |scopes| scopes.push(store)),
                Box::new(move |scopes| narrowed(&mut scopes[0])),
                Box::new(move |scopes| narrowed(&mut scopes[1])),
                Box::new(|scopes| scopes.truncate(1)),
                Box::new(|scopes| scopes[1].parent = Some(scope())),
            ];
            let sent = operation().id;
            assert!(!denied(&admitting(|_| ()), sent));
            for (at, edit) in edits.into_iter().enumerate() {
                assert!(denied(&admitting(edit), sent), "edit {at}");
            }
            let held = admitting(|_| ());
            let absent = OperationId::derive(home(), task(), Serves::Goal, &kind(), &to(1));
            assert!(!denied(&held, absent));
        }

        fn kind() -> EffectKind {
            EffectKind::new("send").expect("a valid label")
        }

        #[test]
        fn the_grounds_of_a_mark_a_bind_and_a_finish_count_the_entries_beside_the_chain() {
            let held = admitting(|_| ());
            let [mark, bind] = marks();
            let beside = |mark: &Mark, view: &Snapshot, judged| {
                let mut grounds = grounds(&mark.verb, mark.lease.as_ref(), view, judged);
                grounds.retain(|ground| !matches!(ground, Ground::Plan { .. }));
                grounds
            };
            let of = |mark: &Mark| beside(mark, &held, true);
            let size = |least| Ground::TooLarge {
                scope: scope(),
                least,
            };
            let settled = Found::SETTLED.map(|answer| Ground::Found {
                task: task(),
                token: FencingToken::INITIAL,
                verb: mark.verb.clone(),
                answer,
            });
            let marked = [Ground::Denied(operation().id), size(61)];
            assert_eq!(of(&mark), [&marked[..], &settled[..]].concat());
            assert_eq!(of(&bind), [size(61)]);
            assert_eq!(of(&step_mark(&[])), []);
            let finish = |handled: Vec<EventId>| Mark {
                verb: Verb::CommitStep {
                    then: super::StepEnd::Finish,
                    handled,
                    waits: Vec::new(),
                    destinations: Vec::new(),
                },
                ..step_mark(&[])
            };
            let unchained = [Ground::Unproven(task()), size(usize::MAX)];
            assert_eq!(of(&finish(Vec::new())), unchained);
            let serving = judging(Serves::Finding(finding()), Box::new(|_, _, _| ()));
            let of = |mark: &Mark| beside(mark, &serving, false);
            assert_eq!(of(&finish(Vec::new())), [size(63)]);
            assert_eq!(of(&finish(vec![event(4, "k1").id])), [size(62)]);
            assert!(size(2).holds(&held));
            assert!(!size(3).holds(&held));
        }

        type Judged = Box<dyn FnOnce(&mut Vec<Scope>, &mut Link, &mut Claim)>;

        #[test]
        fn a_step_over_the_bound_holds_beside_an_open_wait_or_ahead_of_a_completion() {
            let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
            held.state = tod_core::records::TaskState::Running;
            let running = Record::Task(held);
            let view = |rows: Vec<Record>| snapshot([vec![running.clone()], rows].concat());
            let step = |park, wait| Ground::Step {
                task: task(),
                park,
                wait,
                kept: None,
            };
            let mut completion = event(5, "k2");
            completion.correlation_id = Some(correlation());
            completion.task = None;
            let open = Record::Wait(wait(WaitState::Open));
            let settled = Record::Wait(wait(WaitState::Completed));
            let named = Some(correlation());
            assert!(step(false, None).holds(&view(Vec::new())));
            assert!(!step(false, None).holds(&snapshot(Vec::new())));
            assert!(step(true, None).holds(&view(vec![open.clone()])));
            assert!(!step(true, None).holds(&view(vec![settled.clone()])));
            assert!(!step(true, None).holds(&view(Vec::new())));
            assert!(step(true, named).holds(&view(Vec::new())));
            assert!(!step(true, named).holds(&view(vec![Record::Event(completion)])));
            assert!(step(true, named).holds(&view(vec![open])));
            assert!(!step(true, named).holds(&view(vec![settled])));
            let park = Mark {
                verb: Verb::CommitStep {
                    then: super::StepEnd::Park,
                    handled: Vec::new(),
                    waits: vec![correlation()],
                    destinations: vec![to(0); tod_core::ports::record_store::TRANSACTION_BOUND - 1],
                },
                ..step_mark(&[])
            };
            let of = grounds(&park.verb, park.lease.as_ref(), &view(Vec::new()), false);
            assert_eq!(of[..1], [step(true, named)]);
            let stages: Vec<_> = of[1..].iter().map(Ground::stage).collect();
            assert_eq!(stages, Refusal::ALL.map(Refusal::stage));
        }

        #[test]
        fn a_continuing_step_over_the_bound_counts_no_destination_whose_one_operation_is_sent() {
            use tod_core::records::OperationState::{Confirmed, Dispatched, Intended};
            let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
            held.state = tod_core::records::TaskState::Running;
            let running = Record::Task(held);
            let view = |state| {
                let mut stored = operation();
                stored.state = state;
                snapshot(vec![running.clone(), Record::Operation(stored)])
            };
            let step = |spare: usize| {
                let verb = Verb::CommitStep {
                    then: super::StepEnd::Continue,
                    handled: Vec::new(),
                    waits: Vec::new(),
                    destinations: [vec![to(1); spare], vec![to(0)]].concat(),
                };
                let mark = Mark {
                    verb,
                    ..step_mark(&[])
                };
                let of = grounds(&mark.verb, mark.lease.as_ref(), &view(Intended), false);
                of.into_iter().next().expect("the step's ground")
            };
            let bound = tod_core::ports::record_store::TRANSACTION_BOUND;
            let (edge, over) = (step(bound - 2), step(bound - 1));
            assert!(matches!(edge, Ground::Step { .. }), "{edge:?}");
            assert!(edge.holds(&view(Intended)), "65 entries with the intent");
            assert!(!edge.holds(&view(Dispatched)), "64 entries beside it");
            assert!(!edge.holds(&view(Confirmed)));
            assert!(over.holds(&view(Dispatched)), "65 entries beside it");
            assert!(!edge.holds(&snapshot(Vec::new())), "no running task");
        }

        #[test]
        fn planned_gives_the_first_refusal_of_a_request_a_registration_and_a_step() {
            use super::StepEnd::{Continue, Finish, Park};
            use Refusal::{Absent, Foreign, Illegal};
            use tod_core::records::TaskState::{Running, Waiting};
            let row = |state| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                held.state = state;
                held.fencing_token = FencingToken::INITIAL.successor().expect("a token");
                held.lease_holder = tod_core::records::WorkerId::mint(START, 40);
                held.lease_expires_at = Some(START);
                Record::Task(held)
            };
            let view = |state, rows: Vec<Record>| snapshot([vec![row(state)], rows].concat());
            let token = FencingToken::INITIAL.successor().expect("a token");
            let of = |view: &Snapshot, verb: &Verb| planned(view, task(), token, verb);
            let step =
                |then, handled: &[EventId], waits: &[CorrelationId], sends| Verb::CommitStep {
                    then,
                    handled: handled.to_vec(),
                    waits: waits.to_vec(),
                    destinations: vec![to(0); sends],
                };
            let (request, register) = (
                Verb::RequestEffect(to(0)),
                Verb::RegisterWait(correlation()),
            );
            let bare = step(Continue, &[], &[], 0);
            for verb in [&request, &register, &bare] {
                assert_eq!(of(&snapshot(Vec::new()), verb), Some(Absent));
                let next = token.successor().expect("a token");
                let parked = view(Waiting, Vec::new());
                assert_eq!(planned(&parked, task(), next, verb), None);
                assert_eq!(of(&parked, verb), Some(Illegal));
                assert_eq!(of(&view(Running, Vec::new()), verb), None);
            }
            let mut made = Task::new(task(), Serves::Goal, scope(), home(), START);
            made.state = Waiting;
            let unheld = snapshot(vec![Record::Task(made.clone())]);
            assert_eq!(planned(&unheld, task(), made.fencing_token, &request), None);
            made.fencing_token = token;
            let loose = snapshot(vec![Record::Task(made)]);
            assert_eq!(planned(&loose, task(), token, &request), None);

            let mut sent = operation();
            let intended = Record::Operation(sent.clone());
            sent.state = tod_core::records::OperationState::Dispatched;
            assert_eq!(of(&view(Waiting, vec![intended]), &request), Some(Illegal));
            assert_eq!(
                of(&view(Waiting, vec![Record::Operation(sent)]), &request),
                None
            );

            let other = TaskId::mint(START, 30).expect("a time inside the id range");
            let mut foreign = wait(WaitState::Open);
            foreign.task = other;
            let foreign = Record::Wait(foreign);
            let open = Record::Wait(wait(WaitState::Open));
            let settled = Record::Wait(wait(WaitState::Completed));
            assert_eq!(
                of(&view(Waiting, vec![foreign.clone()]), &register),
                Some(Foreign)
            );
            assert_eq!(of(&view(Waiting, vec![open.clone()]), &register), None);

            let plain = event(4, "k1");
            let mut stray = event(6, "k3");
            stray.task = Some(other);
            let mut completion = event(5, "k2");
            completion.correlation_id = Some(correlation());
            let (first, done) = (plain.id, completion.id);
            let handles = |id| step(Continue, &[id], &[], 1);
            let running = |rows: Vec<Record>| view(Running, rows);
            assert_eq!(of(&running(Vec::new()), &handles(first)), Some(Absent));
            assert_eq!(
                of(
                    &running(vec![Record::Event(stray.clone())]),
                    &handles(stray.id)
                ),
                Some(Foreign)
            );
            let plain = Record::Event(plain);
            assert_eq!(of(&running(vec![plain.clone()]), &handles(first)), None);
            let marks = step(Continue, &[first], &[], 0);
            assert_eq!(of(&running(vec![plain.clone()]), &marks), Some(Illegal));
            let names = step(Continue, &[first], &[correlation()], 0);
            assert_eq!(of(&running(vec![plain.clone()]), &names), None);
            assert_eq!(
                of(&running(vec![plain.clone(), foreign]), &names),
                Some(Illegal)
            );

            let bound = Record::Event(completion.clone());
            assert_eq!(
                of(&running(vec![bound.clone()]), &handles(done)),
                Some(Illegal)
            );
            assert_eq!(
                of(&running(vec![bound.clone(), open.clone()]), &handles(done)),
                Some(Illegal)
            );
            assert_eq!(
                of(
                    &running(vec![bound.clone(), settled.clone()]),
                    &handles(done)
                ),
                None
            );

            let park = |handled: &[EventId], waits: &[CorrelationId]| step(Park, handled, waits, 0);
            assert_eq!(of(&running(Vec::new()), &park(&[], &[])), Some(Illegal));
            assert_eq!(
                of(&running(vec![settled.clone()]), &park(&[], &[])),
                Some(Illegal)
            );
            assert_eq!(of(&running(vec![open.clone()]), &park(&[], &[])), None);
            assert_eq!(of(&running(Vec::new()), &park(&[], &[correlation()])), None);
            completion.task = None;
            let early = Record::Event(completion);
            let beside = park(&[], &[correlation()]);
            assert_eq!(of(&running(vec![early.clone()]), &beside), Some(Illegal));
            let listed = park(&[done], &[correlation()]);
            assert_eq!(of(&running(vec![early.clone()]), &listed), Some(Illegal));
            let mut second = wait(WaitState::Open);
            second.correlation_id = CorrelationId::mint(START, 31).expect("a time in range");
            assert_eq!(
                of(&running(vec![early, Record::Wait(second)]), &listed),
                None
            );

            let finish = step(Finish, &[], &[], 0);
            assert_eq!(of(&running(vec![open]), &finish), Some(Illegal));
            assert_eq!(of(&running(vec![settled]), &finish), None);
        }

        #[test]
        fn found_gives_the_sent_operation_of_a_request_and_the_stored_wait_of_a_registration() {
            use Found::{Sent, Stored};
            use tod_core::records::OperationState::Dispatched;
            use tod_core::records::TaskState::{Running, Waiting};
            let token = FencingToken::INITIAL.successor().expect("a token");
            let row = |state| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                held.state = state;
                held.fencing_token = token;
                held.lease_holder = tod_core::records::WorkerId::mint(START, 40);
                held.lease_expires_at = Some(START);
                Record::Task(held)
            };
            let view = |state, rows: Vec<Record>| snapshot([vec![row(state)], rows].concat());
            let of = |view: &Snapshot, verb: &Verb| found(view, task(), token, verb);
            let (request, register) = (
                Verb::RequestEffect(to(0)),
                Verb::RegisterWait(correlation()),
            );
            let mut sent = operation();
            let intended = Record::Operation(sent.clone());
            sent.state = Dispatched;
            let sent = Record::Operation(sent);
            let open = Record::Wait(wait(WaitState::Open));
            let settled = Record::Wait(wait(WaitState::Completed));
            let mut foreign = wait(WaitState::Open);
            foreign.task = TaskId::mint(START, 30).expect("a time inside the id range");
            let foreign = Record::Wait(foreign);
            let rows = vec![sent.clone(), open.clone()];
            let next = token.successor().expect("a token");
            let mut made = Task::new(task(), Serves::Goal, scope(), home(), START);
            made.fencing_token = token;
            let loose = snapshot([vec![Record::Task(made)], rows.clone()].concat());
            for verb in [&request, &register] {
                assert_eq!(of(&snapshot(rows.clone()), verb), None);
                assert_eq!(of(&view(Running, Vec::new()), verb), None);
                let held = view(Running, rows.clone());
                assert_eq!(found(&held, task(), next, verb), None);
                assert_eq!(of(&loose, verb), None);
                assert!(of(&held, verb).is_some());
            }
            assert_eq!(of(&view(Running, vec![intended]), &request), None);
            let elsewhere = Verb::RequestEffect(to(1));
            for state in [Running, Waiting] {
                assert_eq!(of(&view(state, vec![sent.clone()]), &request), Some(Sent));
                assert_eq!(of(&view(state, vec![sent.clone()]), &elsewhere), None);
                let stored = |row: &Record| of(&view(state, vec![row.clone()]), &register);
                assert_eq!(stored(&open), Some(Stored(WaitState::Open)));
                assert_eq!(stored(&settled), Some(Stored(WaitState::Completed)));
                assert_eq!(stored(&foreign), None);
            }
            let lease = Lease::new(task(), token, START);
            let held = view(Running, vec![open]);
            let stages = |verb: &Verb| -> Vec<_> {
                let of = grounds(verb, Some(&lease), &held, false);
                of.iter().map(Ground::stage).collect()
            };
            let plans = Refusal::ALL.map(Refusal::stage);
            assert_eq!(stages(&request), [&plans[..], &[Sent.stage()]].concat());
            let states = Found::STORED.map(Found::stage);
            assert_eq!(stages(&register), [&plans[..], &states[..]].concat());
            let holding: Vec<_> = grounds(&register, Some(&lease), &held, false)
                .into_iter()
                .filter(|ground| ground.holds(&held))
                .collect();
            let ground = Ground::Found {
                task: task(),
                token,
                verb: register,
                answer: Stored(WaitState::Open),
            };
            assert_eq!(holding, [ground]);
        }

        #[test]
        fn found_gives_the_settled_state_of_a_dispatched_operation_of_the_leased_task() {
            use tod_core::records::OperationState::{
                Confirmed, Dispatched, Failed, Intended, Unknown,
            };
            use tod_core::records::TaskState::Running;
            let token = FencingToken::INITIAL.successor().expect("a token");
            let leased = |holder: bool| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                held.state = Running;
                held.fencing_token = token;
                if holder {
                    held.lease_holder = tod_core::records::WorkerId::mint(START, 40);
                    held.lease_expires_at = Some(START);
                }
                Record::Task(held)
            };
            let stored = |state, edit: fn(&mut Operation)| {
                let mut held = operation();
                held.state = state;
                edit(&mut held);
                Record::Operation(held)
            };
            let verb = Verb::Dispatch(operation().id);
            let of = |rows: Vec<Record>| found(&snapshot(rows), task(), token, &verb);
            let own = |state| stored(state, |_| ());
            for state in [Confirmed, Failed, Unknown] {
                let settled = Some(Found::Settled(state));
                assert_eq!(of(vec![leased(true), own(state)]), settled);
                assert_eq!(of(vec![own(state)]), None);
                assert_eq!(of(vec![leased(false), own(state)]), None);
                let next = token.successor().expect("a token");
                let view = snapshot(vec![leased(true), own(state)]);
                assert_eq!(found(&view, task(), next, &verb), None);
                let foreign = stored(state, |held| {
                    held.task = TaskId::mint(START, 30).expect("a time inside the id range");
                });
                assert_eq!(of(vec![leased(true), foreign]), None);
                let elsewhere = stored(state, |held| {
                    let other = ScopeId::mint(START, 31).expect("a time inside the id range");
                    held.compartment = CompartmentId::of(other);
                });
                assert_eq!(of(vec![leased(true), elsewhere]), None);
            }
            assert_eq!(of(vec![leased(true)]), None);
            assert_eq!(of(vec![leased(true), own(Intended)]), None);
            assert_eq!(of(vec![leased(true), own(Dispatched)]), None);
            let lease = Lease::new(task(), token, START);
            let held = snapshot(vec![leased(true), own(Failed)]);
            let opened = grounds(&verb, Some(&lease), &held, false);
            let answers: Vec<_> = opened.iter().map(Ground::stage).collect();
            let states = Found::SETTLED.map(Found::stage);
            assert_eq!(answers[answers.len() - 3..], states);
            let found = |ground: &&Ground| matches!(ground, Ground::Found { .. });
            let holding: Vec<_> = opened.iter().filter(found).collect();
            let holding: Vec<_> = holding
                .into_iter()
                .filter(|ground| ground.holds(&held))
                .collect();
            let ground = Ground::Found {
                task: task(),
                token,
                verb: verb.clone(),
                answer: Found::Settled(Failed),
            };
            assert_eq!(holding, [&ground]);
            assert!(
                !grounds(&verb, None, &held, false)
                    .iter()
                    .any(|ground| found(&ground))
            );
        }

        fn finding() -> SubjectId {
            SubjectId::mint(START, 20).expect("a time inside the id range")
        }

        fn judging(serves: Serves, edit: Judged) -> Snapshot {
            let judges = CompartmentId::of(ScopeId::mint(START, 21).expect("a time in range"));
            let reading = |id| {
                let mut held = granting(id);
                held.authority = held.authority.with_read(judges);
                held
            };
            let mut scopes = vec![reading(scope()), reading(root())];
            let copy = EvidenceRef::Blob(ContentHash::of(b"copy"));
            let id = LinkId::mint(START, 22).expect("a time inside the id range");
            let from = SubjectId::mint(START, 23).expect("a time inside the id range");
            let kind = LinkKind::new("judges").expect("a valid label");
            let owner = Origin::Owner;
            let mut link = Link::new(id, from, finding(), kind, owner, root(), judges, START);
            link.evidence = vec![copy];
            let id = ClaimId::mint(START, 24).expect("a time inside the id range");
            let run = RunId::mint(START, 25).expect("a time inside the id range");
            let said = Statement::new("the verifier ran the copy").expect("a valid statement");
            let mut claim = Claim::new(id, finding(), said, run, false, root(), judges, START);
            claim.state = ClaimState::Verified;
            claim.evidence = vec![copy];
            edit(&mut scopes, &mut link, &mut claim);
            let held = Task::new(task(), serves, scope(), home(), START);
            let rows = [Record::Task(held), Record::Link(link), Record::Claim(claim)];
            let scopes = scopes.into_iter().map(Record::Scope);
            snapshot(rows.into_iter().chain(scopes).collect())
        }

        fn finish_mark() -> Mark {
            let verb = Verb::CommitStep {
                then: super::StepEnd::Finish,
                handled: Vec::new(),
                waits: Vec::new(),
                destinations: Vec::new(),
            };
            Mark {
                verb,
                ..step_mark(&[])
            }
        }

        fn unread(scope: &mut Scope) {
            scope.authority = Authority::empty();
        }

        #[test]
        fn finished_passes_a_counted_link_with_its_verified_result_and_a_link_no_scope_reads() {
            let passing: [Judged; 5] = [
                Box::new(|_, _, _| ()),
                Box::new(|scopes, _, claim| {
                    unread(&mut scopes[0]);
                    claim.state = ClaimState::Disputed;
                }),
                Box::new(|scopes, link, _| {
                    unread(&mut scopes[1]);
                    link.evidence.clear();
                }),
                Box::new(|_, link, claim| {
                    link.origin = Origin::Agent;
                    claim.state = ClaimState::Claimed;
                }),
                Box::new(|_, link, claim| {
                    link.kind = LinkKind::new("cites").expect("a valid label");
                    claim.state = ClaimState::Disputed;
                }),
            ];
            for edit in passing {
                let held = judging(Serves::Finding(finding()), edit);
                let tally = finished(&finish_mark(), &held, &[], &[], 64);
                assert_eq!((concerns(&tally), tally.premises["finished"]), (vec![], 1));
            }
            let disputed: Judged = Box::new(|_, _, claim| claim.state = ClaimState::Disputed);
            let goal = judging(Serves::Goal, disputed);
            assert_eq!(concerns(&finished(&finish_mark(), &goal, &[], &[], 64)), []);
        }

        #[test]
        fn finished_fails_a_counted_link_by_its_result_its_blobs_and_a_broken_chain() {
            let other = EvidenceRef::Blob(ContentHash::of(b"another copy"));
            let second = other;
            let failing: [Judged; 6] = [
                Box::new(|_, _, claim| claim.state = ClaimState::Disputed),
                Box::new(|_, _, claim| claim.state = ClaimState::Claimed),
                Box::new(move |_, _, claim| claim.evidence.insert(0, other)),
                Box::new(move |_, link, _| link.evidence.push(second)),
                Box::new(|_, link, _| link.evidence.clear()),
                Box::new(|scopes, _, _| scopes.truncate(1)),
            ];
            let done = Key::Task(task());
            let failure = [("admitted.finish", Concern::Key(done))];
            let passing = judging(Serves::Finding(finding()), Box::new(|_, _, _| ()));
            let stood = counted(&passing, task()).expect("a snapshot that passes");
            let kinds: Vec<bool> = stood
                .iter()
                .map(|(key, _)| matches!(key, Key::Scope(_)))
                .collect();
            assert_eq!(kinds, [true, true, false, false], "{stood:?}");
            let (mut scope_moved, mut result_moved) = (stood.clone(), stood.clone());
            scope_moved[0].1 += 1;
            result_moved[3].1 += 1;
            let reasons = [
                Unproven::Disputed,
                Unproven::Unverified,
                Unproven::Unverified,
                Unproven::Blobs,
                Unproven::Blobs,
                Unproven::Chain,
            ];
            for (at, edit) in failing.into_iter().enumerate() {
                let held = judging(Serves::Finding(finding()), edit);
                assert_eq!(unproven(&held, task()), Some(reasons[at]), "edit {at}");
                let judged = |passing: &[Counted], room| {
                    let tally = finished(&finish_mark(), &held, passing, &[], room);
                    let accepted = [UNCOUNTED, PAST_ROOM].map(|state| tally.accepted_count(state));
                    (concerns(&tally), tally.premises["finished"], accepted)
                };
                assert_eq!(judged(&[], 64), (failure.to_vec(), 1, [0, 0]), "edit {at}");
                let chain = at == 5;
                let uncounted = if chain {
                    (failure.to_vec(), 1, [0, 0])
                } else {
                    (vec![], 1, [1, 0])
                };
                assert_eq!(
                    judged(std::slice::from_ref(&stood), 64),
                    uncounted,
                    "edit {at}"
                );
                let moved = std::slice::from_ref(&result_moved);
                assert_eq!(
                    judged(moved, 64),
                    (failure.to_vec(), 1, [0, 0]),
                    "edit {at}"
                );
                let past = if chain {
                    (failure.to_vec(), 1, [0, 0])
                } else {
                    (vec![], 1, [0, 1])
                };
                assert_eq!(judged(moved, 1), past, "edit {at}");
                let scoped = std::slice::from_ref(&scope_moved);
                assert_eq!(
                    judged(scoped, 0),
                    (failure.to_vec(), 1, [0, 0]),
                    "edit {at}"
                );
                let other = finished(&step_mark(&[]), &held, &[], &[], 64);
                assert_eq!((concerns(&other), other.premises["finished"]), (vec![], 0));
            }
        }

        #[test]
        fn finished_accepts_a_view_composed_of_two_states_and_fails_a_row_no_state_clears() {
            use std::sync::Arc;
            let passing = judging(Serves::Finding(finding()), Box::new(|_, _, _| ()));
            let claims = passing.records().values();
            let mut claims = claims.filter_map(|held| match held.record() {
                Record::Claim(claim) => Some(claim.clone()),
                _ => None,
            });
            let first = claims.next().expect("the link's result");
            let second = |draw: u128, state: ClaimState, version: u64| {
                let id = ClaimId::mint(START, draw).expect("a time inside the id range");
                let claim = Claim {
                    id,
                    state,
                    ..first.clone()
                };
                Versioned::new(Record::Claim(claim), version)
            };
            let with = |rows: Vec<Versioned>| {
                let kept = passing.records().values().cloned();
                Arc::new(Snapshot::new(
                    START,
                    kept.chain(rows),
                    Vec::new(),
                    Vec::new(),
                ))
            };
            let (disputed, claimed) = (ClaimState::Disputed, ClaimState::Claimed);
            let seconds = |near: (ClaimState, u64), far: (ClaimState, u64)| {
                vec![second(30, near.0, near.1), second(31, far.0, far.1)]
            };
            let one = with(seconds((disputed, 2), (claimed, 2)));
            let other = with(seconds((claimed, 3), (disputed, 3)));
            for state in [&one, &other] {
                assert_eq!(unproven(state, task()), Some(Unproven::Disputed));
            }
            let judged = |states: &[Arc<Snapshot>], after: &Snapshot| {
                let tally = finished(&finish_mark(), after, &[], states, 64);
                (concerns(&tally), tally.accepted_count(COMPOSED))
            };
            let failure = vec![("admitted.finish", Concern::Key(Key::Task(task())))];
            assert_eq!(judged(std::slice::from_ref(&one), &other), (vec![], 1));
            assert_eq!(judged(&[], &other), (failure.clone(), 0));
            assert_eq!(
                judged(std::slice::from_ref(&other), &other),
                (failure.clone(), 0)
            );
            let moved = Claim {
                state: claimed,
                ..first.clone()
            };
            let unsettled = with(vec![
                second(30, claimed, 3),
                second(31, claimed, 3),
                Versioned::new(Record::Claim(moved), 4),
            ]);
            assert_eq!(unproven(&unsettled, task()), Some(Unproven::Unverified));
            assert_eq!(
                judged(std::slice::from_ref(&one), &unsettled),
                (failure.clone(), 0)
            );
            let page = |mut rows: Vec<Versioned>| {
                for n in 0..tod_core::ports::record_store::PAGE_BOUND {
                    let draw = 100 + u128::try_from(n).expect("a small count");
                    let id = ClaimId::mint(START, draw).expect("a time inside the id range");
                    let remark = EvidenceRef::Blob(ContentHash::of(&draw.to_be_bytes()));
                    let claim = Claim {
                        id,
                        evidence: vec![remark],
                        ..first.clone()
                    };
                    rows.push(Versioned::new(Record::Claim(claim), 1));
                }
                with(rows)
            };
            let swings = [
                page(seconds((disputed, 2), (claimed, 2))),
                page(seconds((claimed, 3), (disputed, 3))),
                page(seconds((disputed, 4), (claimed, 4))),
            ];
            assert_eq!(judged(&swings[..1], &swings[1]), (failure, 0));
            assert_eq!(judged(&swings[..2], &swings[2]), (vec![], 1));
        }

        fn page(entry: &IndexEntry, after: Option<&Versioned>, rows: Vec<Versioned>) -> Reading {
            Reading::Page {
                entry: entry.clone(),
                after: after.map(|held| held.record().key()),
                full: rows.len() >= PAGE_BOUND,
                rows,
            }
        }

        /// `walked` supplies the baseline read sequence that `reread` accepts for the `judging` fixture.
        fn walked(after: &Snapshot) -> (Versioned, Versioned, Vec<Reading>) {
            let row = |link: bool| {
                let mut rows = after.records().values().filter(|held| match held.record() {
                    Record::Link(_) => link,
                    Record::Claim(_) => !link,
                    _ => false,
                });
                rows.next().expect("the fixture's row").clone()
            };
            let (link, claim) = (row(true), row(false));
            let links = IndexEntry::OwnerLinkTo(finding());
            let results = IndexEntry::ResultOf(finding());
            let reads = vec![
                Reading::Row(Key::Task(task()), Some(1)),
                page(&links, None, vec![link.clone()]),
                page(&results, None, vec![claim.clone()]),
                page(&links, None, vec![link.clone()]),
            ];
            (link, claim, reads)
        }

        #[test]
        fn reread_names_the_clause_that_the_reads_of_a_finishing_plan_fail() {
            let after = judging(Serves::Finding(finding()), Box::new(|_, _, _| ()));
            let (link, claim, whole) = walked(&after);
            let links = IndexEntry::OwnerLinkTo(finding());
            let results = IndexEntry::ResultOf(finding());
            let moved =
                |held: &Versioned| Versioned::new(held.record().clone(), held.version() + 1);
            let check = |reads: &[Reading], room: usize| reread(&after, reads, task(), room);
            let with = |at: usize, read: Reading| {
                let mut reads = whole.clone();
                reads[at] = read;
                reads
            };
            assert_eq!(check(&whole, 64), Ok(()));
            assert_eq!(check(&whole[1..], 64), Err("reads.plan"));
            let stray = with(1, page(&links, Some(&link), Vec::new()));
            assert_eq!(check(&stray, 64), Err("reads.plan"));
            assert_eq!(check(&whole[..2], 64), Err("reads.verdict"));
            let mut newer = with(1, page(&links, None, vec![moved(&link)]));
            newer[3] = newer[1].clone();
            assert_eq!(check(&newer, 64), Err("reads.verdict"));
            assert_eq!(check(&whole[..3], 64), Err("reads.links"));
            let differs = with(3, page(&links, None, vec![moved(&link)]));
            assert_eq!(check(&differs, 64), Err("reads.links"));
            let early = [&whole[..2], &whole[3..], &whole[2..3]].concat();
            assert_eq!(check(&early, 64), Ok(()));
            let late = [&whole[..1], &whole[2..3], &whole[1..2], &whole[3..]].concat();
            assert_eq!(check(&late, 64), Ok(()));
            assert_eq!(check(&whole[..1], 64), Err("reads.plan"));
            assert_eq!(check(&whole, 0), Err("reads.room"));
            let again =
                |held: &Versioned, version| Reading::Row(held.record().key(), Some(version));
            let by_key = [&whole[..], &[again(&link, 1), again(&claim, 1)]].concat();
            assert_eq!(check(&by_key, 0), Ok(()));
            let stale = [&whole[..], &[again(&link, 1), again(&claim, 2)]].concat();
            assert_eq!(check(&stale, 0), Err("reads.room"));
            let ahead = [
                &whole[..1],
                &[again(&link, 1), again(&claim, 1)],
                &whole[1..],
            ]
            .concat();
            assert_eq!(check(&ahead, 0), Err("reads.room"));
            let filler: Vec<Versioned> = (0..PAGE_BOUND)
                .map(|n| {
                    let draw = 100 + u128::try_from(n).expect("a small count");
                    let Record::Claim(first) = claim.record() else {
                        unreachable!("the fixture's claim")
                    };
                    let id = ClaimId::mint(START, draw).expect("a time inside the id range");
                    let remark = EvidenceRef::Blob(ContentHash::of(&draw.to_be_bytes()));
                    let claim = Claim {
                        id,
                        evidence: vec![remark],
                        ..first.clone()
                    };
                    Versioned::new(Record::Claim(claim), 1)
                })
                .collect();
            let paged = [
                page(&results, None, filler.clone()),
                page(&results, filler.last(), vec![claim.clone()]),
            ];
            let once = [&whole[..2], &paged[..], &whole[3..]].concat();
            assert_eq!(check(&once, 64), Err("reads.results"));
            assert_eq!(check(&[&once[..], &paged[..]].concat(), 64), Ok(()));
            assert_eq!(
                check(&[&once[..], &paged[..1]].concat(), 64),
                Err("reads.plan")
            );
            let goal = judging(Serves::Goal, Box::new(|_, _, _| ()));
            assert_eq!(reread(&goal, &[], task(), 64), Ok(()));
        }

        #[test]
        fn finished_by_takes_a_commit_that_no_state_admits_from_the_reads_of_its_plan() {
            use std::sync::Arc;
            let passing = judging(Serves::Finding(finding()), Box::new(|_, _, _| ()));
            let (_, claim, whole) = walked(&passing);
            let Record::Claim(first) = claim.record() else {
                unreachable!("the fixture's claim")
            };
            let second = Claim {
                id: ClaimId::mint(START, 30).expect("a time inside the id range"),
                state: ClaimState::Disputed,
                ..first.clone()
            };
            let rows = passing.records().values().cloned();
            let rows = rows.chain([Versioned::new(Record::Claim(second), 2)]);
            let after = Snapshot::new(START, rows, Vec::new(), Vec::new());
            assert_eq!(unproven(&after, task()), Some(Unproven::Disputed));
            let judged = |states: &[Arc<Snapshot>], reads: Option<&[Reading]>| {
                let tally = finished_by(&finish_mark(), &after, &[], states, 64, reads);
                let accepted = [REREAD, COMPOSED].map(|name| tally.accepted_count(name));
                (concerns(&tally), accepted)
            };
            let failure = |clause| vec![(clause, Concern::Key(Key::Task(task())))];
            let before = [Arc::new(passing.clone())];
            assert_eq!(judged(&[], Some(&whole)), (vec![], [1, 0]));
            assert_eq!(judged(&before, Some(&whole)), (vec![], [1, 1]));
            assert_eq!(judged(&before, None), (vec![], [0, 1]));
            let once = Some(&whole[..3]);
            assert_eq!(judged(&before, once), (failure("reads.links"), [0, 0]));
            assert_eq!(judged(&[], once), (failure("admitted.finish"), [0, 0]));
            assert_eq!(judged(&[], None), (failure("admitted.finish"), [0, 0]));
        }

        #[test]
        fn finished_by_takes_a_counted_row_past_the_room_from_its_read_by_key() {
            let passing = judging(Serves::Finding(finding()), Box::new(|_, _, _| ()));
            let (_, claim, whole) = walked(&passing);
            let Record::Claim(first) = claim.record() else {
                unreachable!("the fixture's claim")
            };
            let disputed = Claim {
                state: ClaimState::Disputed,
                ..first.clone()
            };
            let rows = passing.records().values().cloned();
            let rows = rows.chain([Versioned::new(Record::Claim(disputed), 2)]);
            let after = Snapshot::new(START, rows, Vec::new(), Vec::new());
            assert_eq!(unproven(&after, task()), Some(Unproven::Disputed));
            let passed = [counted(&passing, task()).expect("a passing state")];
            let judged = |reads: Option<&[Reading]>| {
                let tally = finished_by(&finish_mark(), &after, &passed, &[], 1, reads);
                (concerns(&tally), tally.accepted_count(PAST_ROOM))
            };
            let key = claim.record().key();
            let again =
                |version| [&whole[..], &[Reading::Row(key.clone(), Some(version))]].concat();
            assert_eq!(judged(None), (vec![], 1));
            assert_eq!(judged(Some(&again(1))), (vec![], 1));
            let failure = vec![("reads.room", Concern::Key(Key::Task(task())))];
            assert_eq!(judged(Some(&again(2))), (failure.clone(), 0));
            assert_eq!(judged(Some(&whole)), (failure, 0));
        }

        #[test]
        fn oracle_regressions_continuing_handled_event_needs_its_own_continuation() {
            use tod_core::verbs::{Step, StepEnd, WaitRequest};
            let mut event = event(4, "k1");
            event.status = EventStatus::Handled;
            let other = TaskId::mint(START, 7).unwrap();
            for (end, owner, sends, valid) in [
                (StepEnd::Finish, None, false, true),
                (StepEnd::Continue, None, false, false),
                (StepEnd::Continue, Some(other), false, false),
                (StepEnd::Continue, Some(task()), false, true),
                (StepEnd::Continue, None, true, true),
            ] {
                let mut stored = wait(WaitState::Open);
                stored.task = owner.unwrap_or(task());
                let waits = owner
                    .map(|_| {
                        WaitRequest::new(
                            correlation(),
                            stored.trigger,
                            stored.deadline,
                            stored.cancel_rule,
                        )
                    })
                    .into_iter()
                    .collect();
                let effects = if sends {
                    vec![crate::roles::fixture::send_request()]
                } else {
                    vec![]
                };
                let step = Step::new(vec![event.id], waits, effects, end);
                let mark = Mark {
                    verb: crate::roles::step_verb(&step),
                    ..step_mark(&[])
                };
                let records = vec![
                    Record::Event(event.clone()),
                    Record::Wait(stored),
                    Record::Operation(operation()),
                ];
                let tally = commit_step(&mark, &snapshot(records));
                if valid {
                    assert!(tally.is_clean());
                } else {
                    assert_eq!(
                        concerns(&tally),
                        [("I1.f", Concern::Key(Key::Event(event.id)))]
                    );
                }
            }
        }

        #[test]
        fn commit_step_rejects_each_edit_by_exactly_its_clause() {
            let mut first = event(4, "k1");
            first.status = EventStatus::Handled;
            let mut second = event(6, "k2");
            second.status = EventStatus::Handled;
            let mark = step_mark(&[first.id, second.id]);
            let whole = || {
                vec![
                    Record::Event(first.clone()),
                    Record::Event(second.clone()),
                    Record::Wait(wait(WaitState::Open)),
                    Record::Operation(operation()),
                ]
            };
            let passing = commit_step(&mark, &snapshot(whole()));
            assert!(passing.is_clean());
            assert_eq!(passing.premise_count("commit_step"), 1);
            let mut pending = whole();
            pending[1] = Record::Event(event(6, "k2"));
            let failing = commit_step(&mark, &snapshot(pending));
            assert_eq!(
                concerns(&failing),
                [("I1.f", Concern::Key(Key::Event(second.id)))]
            );
            let mut no_wait = whole();
            no_wait.remove(2);
            let failing = commit_step(&mark, &snapshot(no_wait));
            assert_eq!(
                concerns(&failing),
                [("I6.g", Concern::Key(Key::Wait(correlation())))]
            );
            let intent = ("I6.g", Concern::Key(Key::Task(task())));
            let mut no_intent = whole();
            no_intent.remove(3);
            assert_eq!(
                concerns(&commit_step(&mark, &snapshot(no_intent))),
                std::slice::from_ref(&intent)
            );
            let mut elsewhere = operation();
            elsewhere.destination = to(1);
            let mut moved = whole();
            moved[3] = Record::Operation(elsewhere);
            assert_eq!(
                concerns(&commit_step(&mark, &snapshot(moved))),
                std::slice::from_ref(&intent)
            );
            let mut another = operation();
            another.task = TaskId::mint(START, 7).expect("a time inside the id range");
            let mut theirs = whole();
            theirs[3] = Record::Operation(another);
            assert_eq!(concerns(&commit_step(&mark, &snapshot(theirs))), [intent]);
            let unleased = Mark {
                lease: None,
                ..mark.clone()
            };
            let blind = commit_step(&unleased, &snapshot(whole()));
            assert_eq!(blind.premise_count("commit_step"), 1);
            assert_eq!(
                concerns(&blind),
                [
                    ("I1.f", Concern::Key(Key::Event(first.id))),
                    ("I1.f", Concern::Key(Key::Event(second.id)))
                ],
                "a mark with no lease fails each event it names"
            );
            let mut waitless = whole();
            waitless.remove(2);
            let found = commit_step(&unleased, &snapshot(waitless));
            assert_eq!(
                concerns(&found)[2..],
                [("I6.g", Concern::Key(Key::Wait(correlation())))],
                "a mark with no lease is judged for its waits"
            );
            let named = found.violations.iter().map(|violation| violation.function);
            assert_eq!(named.collect::<Vec<_>>(), ["commit_step"; 3]);
            let mut unbound = first.clone();
            unbound.task = None;
            let lone = Mark {
                verb: Verb::CommitStep {
                    then: super::StepEnd::Finish,
                    handled: vec![first.id],
                    waits: Vec::new(),
                    destinations: Vec::new(),
                },
                ..unleased.clone()
            };
            assert_eq!(
                concerns(&commit_step(&lone, &snapshot(vec![Record::Event(unbound)]))),
                [("I1.f", Concern::Key(Key::Event(first.id)))],
                "an event bound to no task fails I1.f under a mark with no lease"
            );
            let mut foreign = second.clone();
            foreign.task = Some(TaskId::mint(START, 7).expect("a time inside the id range"));
            let mut rebound = whole();
            rebound[1] = Record::Event(foreign);
            assert_eq!(
                concerns(&commit_step(&mark, &snapshot(rebound))),
                [("I1.f", Concern::Key(Key::Event(second.id)))],
                "a handled event of another task is I1.f"
            );
            let other = Mark {
                verb: Verb::Claim(task()),
                ..mark.clone()
            };
            let unjudged = commit_step(&other, &snapshot(Vec::new()));
            assert!(unjudged.is_clean());
            assert_eq!(unjudged.premise_count("commit_step"), 0);
            assert_eq!(
                unjudged.premises.get("commit_step"),
                Some(&0),
                "the rule names its premise also where it judged nothing"
            );
            let gone = commit_step(&mark, &snapshot(whole().split_off(1)));
            assert_eq!(
                concerns(&gone),
                [("I1.f", Concern::Key(Key::Event(first.id)))],
                "a handled event that the snapshot does not hold"
            );
            let mut settled = whole();
            settled[2] = Record::Wait(wait(WaitState::Completed));
            assert!(
                commit_step(&mark, &snapshot(settled)).is_clean(),
                "a wait that the step stored settled by its early completion is stored"
            );
        }

        /// A step of two waits and two intents: the second of each is judged as the first.
        #[test]
        fn commit_step_judges_every_wait_and_every_intent_of_the_step() {
            let second = CorrelationId::mint(START, 8).expect("a time inside the id range");
            let mut later = wait(WaitState::Open);
            later.correlation_id = second;
            let mut elsewhere = operation();
            elsewhere.destination = to(1);
            let kind = EffectKind::new("send").expect("a valid label");
            elsewhere.id = OperationId::derive(home(), task(), Serves::Goal, &kind, &to(1));
            let whole = || {
                vec![
                    Record::Wait(wait(WaitState::Open)),
                    Record::Wait(later.clone()),
                    Record::Operation(operation()),
                    Record::Operation(elsewhere.clone()),
                ]
            };
            let mut mark = step_mark(&[]);
            mark.verb = Verb::CommitStep {
                then: super::StepEnd::Continue,
                handled: Vec::new(),
                waits: vec![correlation(), second],
                destinations: vec![to(0), to(1)],
            };
            let passing = commit_step(&mark, &snapshot(whole()));
            assert!(passing.is_clean());
            assert_eq!(passing.premise_count("commit_step"), 1);
            let mut no_wait = whole();
            no_wait.remove(1);
            assert_eq!(
                concerns(&commit_step(&mark, &snapshot(no_wait))),
                [("I6.g", Concern::Key(Key::Wait(second)))]
            );
            let mut no_intent = whole();
            no_intent.remove(3);
            assert_eq!(
                concerns(&commit_step(&mark, &snapshot(no_intent))),
                [("I6.g", Concern::Key(Key::Task(task())))]
            );
        }

        fn wait_mark() -> Mark {
            let lease = Lease::new(task(), FencingToken::INITIAL, START);
            Mark {
                slot: SlotId(0),
                verb: Verb::RegisterWait(correlation()),
                lease: Some(lease),
            }
        }

        /// The leased task supplies the registration compartment in `start`.
        fn registering() -> Record {
            Record::Task(Task::new(task(), Serves::Goal, scope(), home(), START))
        }

        #[test]
        fn registration_takes_the_compartment_from_the_registering_task() {
            let mut completion = event(5, "c1");
            completion.correlation_id = Some(correlation());
            let mut moved = wait(WaitState::Open);
            moved.compartment = CompartmentId::of(ScopeId::mint(START, 8).expect("an id"));
            let after = snapshot(vec![Record::Wait(moved)]);
            let i3_b = [("I3.b", Concern::Key(Key::Wait(correlation())))];
            let elsewhere = ("registration", Concern::Key(Key::Wait(correlation())));
            for binding in [None, Some(task())] {
                completion.task = binding;
                let start = snapshot(vec![registering(), Record::Event(completion.clone())]);
                let tally = registration(&wait_mark(), &start, &after);
                assert_eq!(
                    concerns(&tally),
                    [i3_b[0].clone(), elsewhere.clone()],
                    "{binding:?}: the stored wait's compartment moves no premise"
                );
                assert_eq!(tally.premise_count("registration"), 1);
                let named = tally.violations.iter().map(|violation| violation.function);
                assert_eq!(named.collect::<Vec<_>>(), ["registration"; 2]);
                let unread = snapshot(vec![Record::Event(completion.clone())]);
                let tally = registration(&wait_mark(), &unread, &after);
                assert_eq!(
                    concerns(&tally),
                    i3_b,
                    "{binding:?}: a start without the task's row judges the completion"
                );
                assert_eq!(tally.premise_count("registration"), 1);
                assert_eq!(tally.violations[0].function, "registration");
                for settled in [
                    WaitState::Completed,
                    WaitState::TimedOut,
                    WaitState::Cancelled,
                ] {
                    let closed = snapshot(vec![Record::Wait(wait(settled))]);
                    let tally = registration(&wait_mark(), &unread, &closed);
                    assert!(
                        tally.is_clean(),
                        "{binding:?}: a start without the task's row passes a {settled:?} wait"
                    );
                    assert_eq!(tally.premise_count("registration"), 1);
                }
                let mut own = completion.clone();
                own.compartment = CompartmentId::of(scope());
                let unread = snapshot(vec![Record::Event(own)]);
                let tally = registration(&wait_mark(), &unread, &after);
                assert_eq!(
                    concerns(&tally),
                    i3_b,
                    "{binding:?}: a start without the task's row judges an event of any compartment"
                );
                assert_eq!(tally.premise_count("registration"), 1);
            }
            let late = registration(&wait_mark(), &snapshot(Vec::new()), &after);
            assert!(late.is_clean(), "{:?}", late.violations);
            assert_eq!(
                late.premise_count("registration"),
                0,
                "a start with no task row and no event counts no premise"
            );
        }

        #[test]
        fn registration_ignores_pending_events_in_another_compartment() {
            assert_ne!(home(), CompartmentId::of(scope()));
            let another = CompartmentId::of(ScopeId::mint(START, 8).expect("an id"));
            let mut foreign = event(5, "c1");
            foreign.correlation_id = Some(correlation());
            let open = snapshot(vec![Record::Wait(wait(WaitState::Open))]);
            for compartment in [another, CompartmentId::of(scope())] {
                foreign.compartment = compartment;
                for binding in [None, Some(task())] {
                    foreign.task = binding;
                    let start = snapshot(vec![registering(), Record::Event(foreign.clone())]);
                    let tally = registration(&wait_mark(), &start, &open);
                    assert!(tally.is_clean(), "{:?}", tally.violations);
                    assert_eq!(tally.premise_count("registration"), 0);
                }
            }
        }

        #[test]
        fn registration_fails_a_completion_taken_behind_the_first_or_from_another_compartment() {
            let mark = wait_mark();
            let pending = |draw, key: &str| {
                let mut completion = event(draw, key);
                completion.task = None;
                completion.correlation_id = Some(correlation());
                completion
            };
            let (first, second) = (pending(5, "c1"), pending(6, "c2"));
            let mut foreign = pending(4, "c0");
            foreign.compartment = CompartmentId::of(ScopeId::mint(START, 8).expect("an id"));
            let rows = [&foreign, &first, &second].map(|event| Record::Event(event.clone()));
            let start = snapshot([vec![registering()], rows.to_vec()].concat());
            let after = |taken: &Event| {
                let mut handled = taken.clone();
                handled.status = EventStatus::Handled;
                handled.task = Some(task());
                let held = [&foreign, &first, &second].map(|event| {
                    let row = if event.id == taken.id {
                        &handled
                    } else {
                        event
                    };
                    Record::Event(row.clone())
                });
                let settled = Record::Wait(wait(WaitState::Completed));
                snapshot([vec![settled], held.to_vec()].concat())
            };
            let passing = registration(&mark, &start, &after(&first));
            assert!(passing.is_clean(), "{passing:?}");
            assert_eq!(passing.premise_count("registration"), 1);
            for wrong in [&second, &foreign] {
                let judged = registration(&mark, &start, &after(wrong));
                let named = ("registration.first", Concern::Key(Key::Event(wrong.id)));
                assert_eq!(concerns(&judged), [named]);
            }
            let late = pending(3, "c3");
            let mut arrived = late.clone();
            arrived.status = EventStatus::Handled;
            arrived.task = Some(task());
            let settled = Record::Wait(wait(WaitState::Completed));
            let rows = [Record::Event(arrived), Record::Event(first.clone())];
            let inside = snapshot([vec![settled], rows.to_vec()].concat());
            let judged = registration(&mark, &start, &inside);
            assert!(
                judged.is_clean(),
                "an earlier completion that arrived inside the call"
            );
        }

        #[test]
        fn registration_rejects_an_open_wait_beside_its_pending_completion() {
            let mark = wait_mark();
            let mut completion = event(5, "c1");
            completion.task = None;
            completion.correlation_id = Some(correlation());
            let start = snapshot(vec![registering(), Record::Event(completion.clone())]);
            let mut handled = completion.clone();
            handled.status = EventStatus::Handled;
            handled.task = Some(task());
            let after_wait =
                |row| snapshot(vec![Record::Event(handled.clone()), Record::Wait(row)]);
            let after = |state| after_wait(wait(state));
            let passing = registration(&mark, &start, &after(WaitState::Completed));
            assert!(passing.is_clean());
            assert_eq!(passing.premise_count("registration"), 1);
            let i3_b = [("I3.b", Concern::Key(Key::Wait(correlation())))];
            let mut misplaced = wait(WaitState::Completed);
            misplaced.compartment = CompartmentId::of(ScopeId::mint(START, 8).expect("an id"));
            let mut misbound = wait(WaitState::Completed);
            misbound.task = TaskId::mint(START, 7).expect("an id");
            let elsewhere = ("registration", Concern::Key(Key::Wait(correlation())));
            let both = [i3_b[0].clone(), elsewhere];
            for (wrong, expected) in [(misplaced, &both[..]), (misbound, &i3_b[..])] {
                let judged = registration(&mark, &start, &after_wait(wrong));
                assert_eq!(
                    concerns(&judged),
                    expected,
                    "a settled wait with the wrong owner"
                );
                assert_eq!(judged.premise_count("registration"), 1);
            }
            let failing = registration(&mark, &start, &after(WaitState::Open));
            assert_eq!(concerns(&failing), i3_b);
            assert_eq!(failing.premise_count("registration"), 1);
            assert_eq!(failing.violations[0].function, "registration");
            let later = tod_core::records::Timestamp::from_millis(START.as_millis() + 1);
            let moved = registration(&mark, &start, &after(WaitState::Open).stamped(later));
            assert_eq!(
                concerns(&moved),
                i3_b,
                "a move of the store's time inside the call"
            );
            for closed in [WaitState::TimedOut, WaitState::Cancelled] {
                let judged = registration(&mark, &start, &after(closed));
                assert!(judged.is_clean(), "{closed:?} is not Open");
                assert_eq!(judged.premise_count("registration"), 1);
            }
            let mut another = wait(WaitState::Open);
            another.correlation_id = CorrelationId::mint(START, 8).expect("an id");
            let absent = after_wait(another);
            let unstored = registration(&mark, &start, &absent);
            assert!(unstored.is_clean(), "another id's wait is not this call's");
            assert_eq!(unstored.premise_count("registration"), 0);
            assert_eq!(unstored.premises.get("registration"), Some(&0));
            let mut bound = completion.clone();
            bound.task = Some(task());
            for early in [completion.clone(), bound] {
                let start = snapshot(vec![registering(), Record::Event(early.clone())]);
                let missed = snapshot(vec![
                    Record::Event(early),
                    Record::Wait(wait(WaitState::Open)),
                ]);
                assert!(
                    tod_core::predicates::i3_a(&missed).is_clean(),
                    "the missed lookup leaves every state predicate clean"
                );
                let failing = registration(&mark, &start, &missed);
                assert_eq!(concerns(&failing), i3_b, "a completion left pending");
                assert_eq!(failing.premise_count("registration"), 1);
                let late = registration(&mark, &snapshot(vec![registering()]), &missed);
                assert_eq!(late.premise_count("registration"), 0, "a late arrival");
            }
            let mut ours = completion.clone();
            ours.task = Some(task());
            let early = snapshot(vec![registering(), Record::Event(ours.clone())]);
            let mut theirs = wait(WaitState::Open);
            theirs.task = TaskId::mint(START, 7).expect("an id");
            let owner = snapshot(vec![Record::Event(ours), Record::Wait(theirs)]);
            let judged = registration(&mark, &early, &owner);
            assert_eq!(
                concerns(&judged),
                i3_b,
                "the lease's task, not the stored wait's, names the completion"
            );
            assert_eq!(judged.premise_count("registration"), 1);
            let open = after(WaitState::Open);
            let unjudged = |mut start: Vec<Record>| {
                start.push(registering());
                let tally = registration(&mark, &snapshot(start), &open);
                assert!(tally.is_clean());
                assert_eq!(tally.premise_count("registration"), 0);
            };
            let registered = vec![
                Record::Event(completion.clone()),
                Record::Wait(wait(WaitState::Open)),
            ];
            unjudged(registered);
            let mut other = completion.clone();
            other.correlation_id = Some(CorrelationId::mint(START, 8).expect("an id"));
            unjudged(vec![Record::Event(other)]);
            let mut bound = completion.clone();
            bound.task = Some(TaskId::mint(START, 7).expect("an id"));
            unjudged(vec![Record::Event(bound)]);
            let lost = vec![
                Record::Event(completion.clone()),
                Record::Wait(wait(WaitState::TimedOut)),
            ];
            unjudged(lost);
            let mut settled = completion;
            settled.status = EventStatus::Handled;
            unjudged(vec![Record::Event(settled)]);
            for verb in [Verb::Claim(task()), Verb::RegisterWait(correlation())] {
                let lease = if matches!(verb, Verb::Claim(_)) {
                    mark.lease.clone()
                } else {
                    None
                };
                let other = Mark {
                    slot: SlotId(0),
                    verb,
                    lease,
                };
                let tally = registration(&other, &start, &open);
                assert_eq!(tally.premise_count("registration"), 0);
            }
        }
    }
}
