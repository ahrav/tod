//! The slot context: one simulated worker's kernel handle over its wrapped ports, and the marks around each verb.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{
    IndexEntry, Record, RecordStore, TRANSACTION_BOUND, Versioned,
};
use tod_core::predicates::{Concern, Snapshot, Tally, Violation};
use tod_core::records::{
    ClaimState, CompartmentId, CorrelationId, EventId, EventStatus, EvidenceRef, FencingToken, Key,
    Link, Operation, OperationState, Origin, Scope, ScopeId, Serves, SourceId, Task, TaskId,
    TaskState, Timestamp, Wait, WaitState, WorkerId,
};
use tod_core::verbs::{IntakeHealth, Lease, StepEnd};
use tod_kernel::{Kernel, KernelError};

use crate::ports::{Asked, Engine, Found, Probe, Reading, SlotId, Stage, Verb, Window, hold};
use crate::report::{Counts, Word};
use crate::seed::below;
use crate::world::{Filled, JUDGES, World};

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

    pub fn found(&self) -> Option<Option<Found>> {
        self.shared.engine.found(self.slot)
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
        let held = scope_row(snapshot, id).filter(|held| held.is_well_formed())?;
        next = held.parent;
        chain.push(held);
    }
    Some(chain)
}

pub(crate) fn scope_row(snapshot: &Snapshot, id: ScopeId) -> Option<&Scope> {
    match snapshot.records().get(&Key::Scope(id))?.record() {
        Record::Scope(scope) => Some(scope),
        _ => None,
    }
}

fn store_paused(snapshot: &Snapshot) -> bool {
    scope_row(snapshot, ScopeId::STORE).is_some_and(|scope| scope.paused_at.is_some())
}

/// A link counts when it targets the task's finding, its origin is the owner, its kind is `judges` and every
/// scope in the task's chain has authority to read the link's compartment.
pub fn protected(snapshot: &Snapshot, task: TaskId) -> bool {
    let Some(task) = snapshot.task(task) else {
        return false;
    };
    let Serves::Finding(finding) = task.serves else {
        return true;
    };
    let Some(chain) = chain(snapshot, task.scope) else {
        return false;
    };
    let rows = || snapshot.records().values().map(Versioned::record);
    let counts = |link: &Link| {
        link.to == finding
            && link.origin == Origin::Owner
            && link.kind.as_str() == JUDGES
            && chain
                .iter()
                .all(|scope| scope.authority.can_read(link.compartment))
    };
    let mut links = rows().filter_map(|row| match row {
        Record::Link(link) if counts(link) => Some(link),
        _ => None,
    });
    let mut claims: Option<Vec<(&EvidenceRef, ClaimState)>> = None;
    links.all(|link| {
        let blob = |piece: &&EvidenceRef| matches!(piece, EvidenceRef::Blob(_));
        let mut blobs = link.evidence.iter().filter(blob);
        let (Some(copy), None) = (blobs.next(), blobs.next()) else {
            return false;
        };
        let claims = claims.get_or_insert_with(|| {
            rows()
                .filter_map(|row| match row {
                    Record::Claim(claim) if claim.subject == finding => {
                        claim.evidence.first().map(|first| (first, claim.state))
                    }
                    _ => None,
                })
                .collect()
        });
        let (mut verified, mut disputed) = (false, false);
        for (_, state) in claims.iter().filter(|(first, _)| *first == copy) {
            verified |= *state == ClaimState::Verified;
            disputed |= *state == ClaimState::Disputed;
        }
        verified && !disputed
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ground {
    Unproven(TaskId),
    TooLarge {
        scope: Option<ScopeId>,
        least: usize,
    },
    FinishWithWaits {
        task: TaskId,
        waits: BTreeSet<CorrelationId>,
        handled: BTreeSet<EventId>,
    },
    Walk {
        scope: ScopeId,
        least: usize,
    },
}

impl Ground {
    #[must_use]
    pub const fn stage(&self) -> Stage {
        match self {
            Self::Unproven(_) => Stage::Protected,
            Self::TooLarge { .. } | Self::FinishWithWaits { .. } | Self::Walk { .. } => Stage::Size,
        }
    }

    /// `take` sets `window.refused` when `ground.holds(state)` returns `true`; otherwise, `take` sets
    /// `window.passed`.
    #[must_use]
    pub fn holds(&self, snapshot: &Snapshot) -> bool {
        match *self {
            Self::Unproven(task) => !protected(snapshot, task),
            Self::TooLarge { scope, least } => chain_reaches(snapshot, scope, least),
            Self::FinishWithWaits {
                task,
                ref waits,
                ref handled,
            } => oversized_finish(snapshot, task, waits, handled),
            Self::Walk { scope, least } => walked(snapshot, scope) >= least,
        }
    }
}

fn chain_reaches(snapshot: &Snapshot, scope: Option<ScopeId>, least: usize) -> bool {
    match scope {
        Some(scope) => chain(snapshot, scope).is_some_and(|chain| chain.len() >= least),
        None => least == 0,
    }
}

fn oversized_finish(
    snapshot: &Snapshot,
    task: TaskId,
    waits: &BTreeSet<CorrelationId>,
    handled: &BTreeSet<EventId>,
) -> bool {
    let Some(task) = snapshot.task(task) else {
        return false;
    };
    let mut new = BTreeSet::new();
    for &id in waits {
        match snapshot.wait(id) {
            None => {
                new.insert(id);
            }
            Some(wait) if wait.task == task.id && wait.state == WaitState::Open => return false,
            Some(_) => (),
        }
    }
    let mut beside = 2 + handled.len() + new.len();
    if !new.is_empty() {
        for event in snapshot.events() {
            if event.status == EventStatus::Pending
                && event.compartment == task.compartment
                && event.task.is_none_or(|bound| bound == task.id)
                && event.correlation_id.is_some_and(|id| new.remove(&id))
            {
                beside += usize::from(!handled.contains(&event.id));
                if new.is_empty() {
                    break;
                }
            }
        }
    }
    let scope = matches!(task.serves, Serves::Finding(_)).then_some(task.scope);
    new.is_empty() && chain_reaches(snapshot, scope, least(beside))
}

/// `walked` counts the scopes whose rows the kernel's `scope_chain` loads from `scope` in `snapshot`, an absent
/// or ill-formed row included; the count ends ahead of a repeated scope and of `ScopeId::STORE`.
fn walked(snapshot: &Snapshot, scope: ScopeId) -> usize {
    let (mut seen, mut next) = (BTreeSet::new(), Some(scope));
    while let Some(id) = next.filter(|&id| id != ScopeId::STORE && seen.insert(id)) {
        let held = scope_row(snapshot, id).filter(|held| held.is_well_formed());
        next = held.and_then(|held| held.parent);
    }
    seen.len()
}

/// `grounds` can produce grounds only when `opens(verb)` returns `true`.
#[must_use]
pub const fn opens(verb: &Verb) -> bool {
    matches!(
        verb,
        Verb::Bind(_)
            | Verb::Dispatch(_)
            | Verb::CommitStep {
                then: StepEnd::Finish,
                ..
            }
    )
}

/// `least(beside)` is the minimum chain length at which a commit with `beside` entries beside the chain passes
/// `TRANSACTION_BOUND`.
fn least(beside: usize) -> usize {
    (TRANSACTION_BOUND + 1).saturating_sub(beside)
}

#[must_use]
pub fn grounds(
    verb: &Verb,
    lease: Option<&Lease>,
    snapshot: &Snapshot,
    judged: bool,
) -> Vec<Ground> {
    let mut grounds = Vec::new();
    if !opens(verb) {
        return grounds;
    }
    match (verb, lease) {
        (Verb::Bind(event), _) => {
            if let Some(event) = snapshot.event(*event) {
                let scope = event.scope;
                grounds.push(Ground::Walk {
                    scope,
                    least: least(4),
                });
            }
        }
        (Verb::Dispatch(_), Some(lease)) => {
            if let Some(task) = snapshot.task(lease.task) {
                let scope = task.scope;
                grounds.push(Ground::TooLarge {
                    scope: Some(scope),
                    least: least(4),
                });
            }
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
                let handled = handled.iter().copied().collect::<BTreeSet<_>>();
                let ground = if waits.is_empty() {
                    Ground::TooLarge {
                        scope: matches!(task.serves, Serves::Finding(_)).then_some(task.scope),
                        least: least(2 + handled.len()),
                    }
                } else {
                    Ground::FinishWithWaits {
                        task: task.id,
                        waits: waits.iter().copied().collect(),
                        handled,
                    }
                };
                grounds.push(ground);
            }
        }
        _ => {}
    }
    grounds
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

/// `wakes` returns the task row expected after its wait settles.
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

/// `woke` counts one premise per wait that transitions from `Open` in `before` to settled in `after`.
pub fn woke(before: &Snapshot, after: &Snapshot) -> Tally {
    const NAME: &str = "woke";
    let mut tally = rule(NAME, false);
    let version = |held: &Snapshot, key: &Key| held.records().get(key).map(Versioned::version);
    for wait in after.waits().filter(|wait| wait.state != WaitState::Open) {
        let open = |held: &Wait| held.state == WaitState::Open;
        if !before.wait(wait.correlation_id).is_some_and(open) {
            continue;
        }
        tally = tally.join(rule(NAME, true));
        let ahead = before.task(wait.task);
        let stated = ahead.map(wakes);
        if stated.as_ref() != after.task(wait.task) {
            fail(&mut tally, NAME, "woke.task", Key::Task(wait.task));
        }
        let written = stated.as_ref() != ahead;
        for key in after.records().keys() {
            let Key::Task(put) = key else { continue };
            let moved = version(before, key) != version(after, key);
            if moved && (*put != wait.task || !written) {
                fail(&mut tally, NAME, "woke.put", key.clone());
            }
        }
    }
    tally
}

fn fenced(held: &Task, token: FencingToken) -> bool {
    let granted = (1..u64::MAX).contains(&token.get());
    held.fencing_token == token && granted && held.lease_holder.is_some() && held.is_well_formed()
}

pub type Counted = Vec<(Key, u64)>;

/// `counted` returns the rows that the protected check of `task` rests on in `snapshot`, each with its store
/// version: scopes in task-to-root order, then each counting link followed by the first `Verified` claim for
/// the finding whose first evidence item matches the link's first blob.
#[must_use]
pub fn counted(snapshot: &Snapshot, task: TaskId) -> Option<Counted> {
    if !protected(snapshot, task) {
        return None;
    }
    let held = snapshot.task(task)?;
    let Serves::Finding(finding) = held.serves else {
        return Some(Vec::new());
    };
    let chain = chain(snapshot, held.scope)?;
    let mut rows = Vec::new();
    for scope in &chain {
        let key = Key::Scope(scope.id);
        let version = snapshot.records().get(&key)?.version();
        rows.push((key, version));
    }
    for (key, row) in snapshot.records() {
        let Record::Link(link) = row.record() else {
            continue;
        };
        let reads = |scope: &&Scope| scope.authority.can_read(link.compartment);
        let judges = link.origin == Origin::Owner && link.kind.as_str() == JUDGES;
        if link.to != finding || !judges || !chain.iter().all(reads) {
            continue;
        }
        let blob = |piece: &&EvidenceRef| matches!(piece, EvidenceRef::Blob(_));
        let copy = link.evidence.iter().find(blob)?;
        let verified = |held: &&Versioned| match held.record() {
            Record::Claim(claim) => {
                claim.subject == finding
                    && claim.evidence.first() == Some(copy)
                    && claim.state == ClaimState::Verified
            }
            _ => false,
        };
        let result = snapshot.records().values().find(verified)?;
        rows.push((key.clone(), row.version()));
        rows.push((result.record().key(), result.version()));
    }
    Some(rows)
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

fn reread(rows: &[(Key, u64)], room: usize, reads: &[Reading]) -> bool {
    use IndexEntry::{OwnerLinkTo, ResultOf};
    let walked =
        |seen: &Reading| matches!(seen.asked, Asked::Page(OwnerLinkTo(_) | ResultOf(_), _));
    let behind = &reads[reads.iter().rposition(walked).map_or(0, |at| at + 1)..];
    let results = rows.iter().filter(|(key, _)| !matches!(key, Key::Scope(_)));
    results.skip(room).all(|(key, version)| {
        let again = [(key.clone(), Some(*version))];
        let by_key = |seen: &Reading| seen.asked == Asked::Row && seen.rows == again;
        behind.iter().any(by_key)
    })
}

pub fn finished(
    mark: &Mark,
    after: &Snapshot,
    window: Option<Window>,
    passing: &[Counted],
    room: usize,
    reads: &[Reading],
) -> Tally {
    const NAME: &str = "finished";
    let mut tally = rule(NAME, true);
    let Some((lease, window)) = mark.lease.as_ref().zip(window) else {
        return tally;
    };
    if protected(after, lease.task) {
        return tally;
    }
    if !window.passed {
        fail(&mut tally, NAME, "admitted.finish", Key::Task(lease.task));
        return tally;
    }
    let held = |room: usize| passing.iter().filter(move |rows| stands(rows, after, room));
    if held(usize::MAX).next().is_none()
        && held(room).next().is_some()
        && !held(room).any(|rows| reread(rows, room, reads))
    {
        fail(&mut tally, NAME, "reads.room", Key::Task(lease.task));
    }
    tally
}

/// `found` reports the outcome that `view` records for `verb` when `task` passes the fence check for `token`.
#[must_use]
pub fn found(view: &Snapshot, task: TaskId, token: FencingToken, verb: &Verb) -> Option<Found> {
    use OperationState::{Confirmed, Failed, Intended, Unknown};
    let held = view.task(task)?;
    if !fenced(held, token) {
        return None;
    }
    match verb {
        Verb::RequestEffect(to) => {
            let sent = |stored: &Operation| {
                stored.task == task && stored.destination == *to && stored.state != Intended
            };
            view.operations().any(sent).then_some(Found::Sent)
        }
        Verb::RegisterWait(id) => {
            let stored = view.wait(*id).filter(|stored| stored.task == task);
            stored.map(|stored| Found::Stored(stored.state))
        }
        Verb::Dispatch(id) => {
            let own =
                |stored: &&Operation| stored.task == task && stored.compartment == held.compartment;
            let stored = view.operation(*id).filter(own)?;
            if matches!(stored.state, Confirmed | Failed | Unknown) {
                return Some(Found::Settled(stored.state));
            }
            let sends = |scope: &&Scope| {
                scope.paused_at.is_none() && scope.authority.can_publish(&stored.destination)
            };
            let granted = chain(view, held.scope).is_some_and(|chain| chain.iter().all(sends));
            let deferred = held.exposed && held.read_private;
            (store_paused(view) || !granted || deferred).then_some(Found::Denied)
        }
        _ => None,
    }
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
    let completion = start.events().any(|event| {
        event.correlation_id == Some(correlation)
            && home.is_none_or(|home| event.compartment == home)
            && event.status == EventStatus::Pending
            && event.task.is_none_or(|task| task == lease.task)
    });
    if start.wait(correlation).is_some() || !completion {
        return rule(NAME, false);
    }
    let mut tally = rule(NAME, true);
    if wait.state == WaitState::Open
        || wait.task != lease.task
        || home.is_some_and(|home| wait.compartment != home)
    {
        fail(&mut tally, NAME, "I3.b", Key::Wait(correlation));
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
        use tod_core::ports::record_store::{Record, Versioned};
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
            Ground, Mark, admitted, commit_step, grounds, opens, protected, registration, wakes,
            woke,
        };
        use crate::ports::{SlotId, Verb};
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
            let authority = Authority::empty().with_publish(to(0)).with_publish(to(1));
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

        fn lacking(key: &Key) -> Snapshot {
            let held = admitting(|_| ());
            let rows = held.records().values().map(Versioned::record);
            snapshot(rows.filter(|row| row.key() != *key).cloned().collect())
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
            let mailing = |scope: &mut Scope| {
                scope.authority = Authority::empty().with_publish(to(0));
            };
            let edits: [Edit; 3] = [
                Box::new(|_| ()),
                Box::new(move |scopes| mailing(&mut scopes[0])),
                Box::new(move |scopes| mailing(&mut scopes[1])),
            ];
            for edit in edits {
                let held = admitting(edit);
                for mark in marks() {
                    let tally = admitted(&mark, &held);
                    assert_eq!(concerns(&tally), [], "{:?}", mark.verb);
                    assert_eq!(tally.premises["admitted"], 1);
                }
            }
            let held = admitting(|_| ());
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
            let tracking = |scope: &mut Scope| {
                scope.authority = Authority::empty().with_publish(to(1));
            };
            let paused = |scope: &mut Scope| scope.paused_at = Some(START);
            let edits: [Edit; 10] = [
                Box::new(move |scopes| narrowed(&mut scopes[0])),
                Box::new(move |scopes| narrowed(&mut scopes[1])),
                Box::new(move |scopes| tracking(&mut scopes[0])),
                Box::new(move |scopes| tracking(&mut scopes[1])),
                Box::new(|scopes| scopes.truncate(1)),
                Box::new(move |scopes| {
                    scopes.truncate(1);
                    paused(&mut scopes[0]);
                }),
                Box::new(|scopes| scopes[1].parent = Some(scope())),
                Box::new(|scopes| scopes[0].parent = Some(ScopeId::STORE)),
                Box::new(move |scopes| {
                    paused(&mut scopes[0]);
                    scopes[1].parent = Some(ScopeId::STORE);
                    scopes.push(Scope::store(START));
                }),
                Box::new(|scopes| scopes[1].scope = scope()),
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

        type Judged = Box<dyn FnOnce(&mut Vec<Scope>, &mut Claim)>;

        fn finding() -> SubjectId {
            SubjectId::mint(START, 20).expect("a time inside the id range")
        }

        fn judging(edit: Judged) -> Snapshot {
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
            edit(&mut scopes, &mut claim);
            let serves = Serves::Finding(finding());
            let held = Task::new(task(), serves, scope(), home(), START);
            let rows = [Record::Task(held), Record::Link(link), Record::Claim(claim)];
            let scopes = scopes.into_iter().map(Record::Scope);
            snapshot(rows.into_iter().chain(scopes).collect())
        }

        fn unread(scope: &mut Scope) {
            *scope = granting(scope.id);
        }

        #[test]
        fn the_grounds_of_a_mark_a_bind_and_a_finish_count_the_entries_beside_the_chain() {
            let held = admitting(|_| ());
            let [mark, bind] = marks();
            let of = |mark: &Mark| grounds(&mark.verb, mark.lease.as_ref(), &held, true);
            let size = |least| Ground::TooLarge {
                scope: Some(scope()),
                least,
            };
            let walk = |least| Ground::Walk {
                scope: scope(),
                least,
            };
            assert_eq!(of(&mark), [size(61)]);
            assert_eq!(of(&bind), [walk(61)]);
            assert_eq!(of(&step_mark(&[])), []);
            let finish = |handled: Vec<EventId>, waits: Vec<CorrelationId>| Mark {
                verb: Verb::CommitStep {
                    then: super::StepEnd::Finish,
                    handled,
                    waits,
                    destinations: Vec::new(),
                },
                ..step_mark(&[])
            };
            let unchained = [
                Ground::Unproven(task()),
                Ground::TooLarge {
                    scope: None,
                    least: 63,
                },
            ];
            assert_eq!(of(&finish(Vec::new(), Vec::new())), unchained);
            assert_eq!(unchained[1].stage(), crate::ports::Stage::Size);
            assert!(!unchained[1].holds(&held));
            let marks = [mark.clone(), bind.clone(), step_mark(&[])];
            let finishing = finish(Vec::new(), vec![correlation()]);
            let open = [true, true, false, true];
            let verbs = marks.iter().chain([&finishing]);
            assert_eq!(
                verbs.map(|mark| opens(&mark.verb)).collect::<Vec<_>>(),
                open
            );
            let alpha = SourceId::new("alpha").expect("a valid source");
            let closed = [
                Verb::Intake(alpha),
                Verb::Claim(task()),
                Verb::RegisterWait(correlation()),
            ];
            for verb in closed {
                assert!(!opens(&verb), "{verb:?}");
            }
            let serving = judging(Box::new(|_, _| ()));
            let of = |mark: &Mark| grounds(&mark.verb, mark.lease.as_ref(), &serving, false);
            assert_eq!(of(&finish(Vec::new(), Vec::new())), [size(63)]);
            let handled = vec![event(4, "k1").id];
            assert_eq!(of(&finish(handled.clone(), Vec::new())), [size(62)]);
            let twice = vec![handled[0], handled[0]];
            assert_eq!(of(&finish(twice, Vec::new())), [size(62)]);
            let named = of(&finish(handled, vec![correlation()]));
            assert_eq!(
                named,
                [Ground::FinishWithWaits {
                    task: task(),
                    waits: std::collections::BTreeSet::from([correlation()]),
                    handled: std::collections::BTreeSet::from([event(4, "k1").id]),
                }]
            );
            assert_eq!(named[0].stage(), crate::ports::Stage::Size);
            assert!(!named[0].holds(&serving));
            assert!(size(2).holds(&held));
            assert!(!size(3).holds(&held));
            assert!(walk(2).holds(&held));
            assert!(!walk(3).holds(&held));
            let unrooted = lacking(&Key::Scope(root()));
            assert!(!size(2).holds(&unrooted));
            assert!(walk(2).holds(&unrooted));
            assert!(!walk(3).holds(&unrooted));
            let looped = admitting(|scopes| scopes[1].parent = Some(scope()));
            assert!(!size(2).holds(&looped));
            assert!(walk(2).holds(&looped));
            assert!(!walk(3).holds(&looped));
            let ill = admitting(|scopes| scopes[0].scope = root());
            assert!(!size(1).holds(&ill));
            assert!(walk(1).holds(&ill));
            assert!(!walk(2).holds(&ill));
        }

        #[test]
        fn finish_size_without_scope_guards_counts_distinct_event_puts() {
            use super::{
                A, Expect, RecordStore, Step, StepEnd, Transaction, rig, source, step_verb,
            };
            let rig = rig();
            let mut slot = rig.slot(A, 0);
            let world = &rig.shared.world;
            let scope = world.snapshot().cursor(source(0)).unwrap().scope;
            let row = Task::new(task(), Serves::Goal, scope, home(), START);
            let mut put = Transaction::new().put(Record::Task(row), Expect::Absent);
            let events: Vec<_> = (0..63).map(|n| event(n, &format!("e{n}"))).collect();
            for mut event in events.iter().cloned() {
                event.status = EventStatus::Handled;
                put = put.put(Record::Event(event), Expect::Absent);
            }
            world.host().record_store().commit(put).unwrap();
            let lease = slot
                .call(Verb::Claim(task()), None, |k| k.claim(task()))
                .unwrap();
            let state = world.snapshot();
            for count in [63, 62] {
                let mut handled: Vec<_> = events[..count].iter().map(|event| event.id).collect();
                handled.push(handled[0]);
                let step = Step::new(handled, vec![], vec![], StepEnd::Finish);
                let verb = step_verb(&step);
                let size = grounds(&verb, Some(&lease), &state, false);
                let result = slot.call(verb, Some(&lease), |k| k.commit_step(&lease, step));
                let expected = if count == 63 {
                    Err(tod_kernel::KernelError::TooLarge)
                } else {
                    Ok(())
                };
                assert_eq!(result, expected);
                assert_eq!(size.len(), 1);
                assert_eq!(size[0].holds(&state), count == 63);
            }
        }

        #[test]
        fn finish_size_recounts_waits_and_the_first_matching_completion_in_each_state() {
            let events: Vec<_> = (0..59).map(|n| event(n, &format!("e{n}"))).collect();
            let mut rows = vec![
                Record::Task(Task::new(
                    task(),
                    Serves::Finding(finding()),
                    scope(),
                    home(),
                    START,
                )),
                Record::Scope(granting(scope())),
                Record::Scope(granting(root())),
            ];
            rows.extend(events.iter().cloned().map(Record::Event));
            let mut extra = event(100, "extra");
            extra.task = None;
            extra.correlation_id = Some(correlation());
            rows.push(Record::Event(extra));
            let verb = Verb::CommitStep {
                then: super::StepEnd::Finish,
                handled: events.iter().map(|e| e.id).collect(),
                waits: vec![correlation(); 2],
                destinations: vec![],
            };
            let mut registered = rows.clone();
            registered.push(Record::Wait(wait(WaitState::Completed)));
            let registered = snapshot(registered);
            let size = grounds(&verb, step_mark(&[]).lease.as_ref(), &registered, false);
            assert_eq!(size.len(), 1, "a registered wait still opens a size window");
            assert!(!size[0].holds(&registered), "63 entries");
            assert!(
                size[0].holds(&snapshot(rows.clone())),
                "65 with a new wait and event"
            );
            let mut first = events[0].clone();
            first.correlation_id = Some(correlation());
            rows.push(Record::Event(first));
            assert!(
                !size[0].holds(&snapshot(rows)),
                "64 when the first completion is listed"
            );
        }

        #[test]
        fn the_ground_of_a_finish_that_names_waits_counts_the_rows_its_commit_puts_in_each_state() {
            let other = TaskId::mint(START, 26).expect("a time inside the id range");
            let events: Vec<_> = (0..63).map(|n| event(n, &format!("e{n}"))).collect();
            let rows = |serves: Serves, extra: Vec<Record>| {
                let held = Task::new(task(), serves, scope(), home(), START);
                let scopes = [granting(scope()), granting(root())].map(Record::Scope);
                let stored = events.iter().cloned().map(Record::Event);
                let rows = [Record::Task(held)].into_iter().chain(scopes);
                snapshot(rows.chain(stored).chain(extra).collect())
            };
            let chained = |extra| rows(Serves::Finding(finding()), extra);
            let lease = step_mark(&[]).lease;
            let ground = |handled: usize| {
                let verb = Verb::CommitStep {
                    then: super::StepEnd::Finish,
                    handled: events[..handled].iter().map(|event| event.id).collect(),
                    waits: vec![correlation()],
                    destinations: Vec::new(),
                };
                let [size] = <[Ground; 1]>::try_from(grounds(
                    &verb,
                    lease.as_ref(),
                    &chained(Vec::new()),
                    false,
                ))
                .expect("one ground of a finish that names a wait");
                assert_eq!(size.stage(), crate::ports::Stage::Size);
                size
            };
            let stored = |state, owner| {
                let mut wait = wait(state);
                wait.task = owner;
                vec![Record::Wait(wait)]
            };
            let settled = || stored(WaitState::Completed, task());
            assert!(
                ground(61).holds(&chained(settled())),
                "63 entries and 2 scopes"
            );
            assert!(
                !ground(60).holds(&chained(settled())),
                "62 entries and 2 scopes"
            );
            let open = chained(stored(WaitState::Open, task()));
            assert!(!ground(61).holds(&open), "an open wait of the task");
            let foreign = chained(stored(WaitState::Open, other));
            assert!(ground(61).holds(&foreign), "an open wait of another task");
            let completion = |edit: fn(&mut Event)| {
                let mut event = event(100, "completion");
                event.task = None;
                event.correlation_id = Some(correlation());
                edit(&mut event);
                vec![Record::Event(event)]
            };
            let unlisted = || chained(completion(|_| ()));
            assert!(
                ground(59).holds(&unlisted()),
                "a new wait and its completion"
            );
            assert!(!ground(58).holds(&unlisted()), "one entry under the bound");
            let own = chained(completion(|event| event.task = Some(task())));
            assert!(ground(59).holds(&own), "a completion bound to the task");
            assert!(!ground(59).holds(&chained(Vec::new())), "no completion");
            let apart = |event: &mut Event| event.compartment = CompartmentId::of(root());
            assert!(
                !ground(59).holds(&chained(completion(apart))),
                "a completion of another compartment"
            );
            let bound: fn(&mut Event) = |event| {
                event.task = Some(TaskId::mint(START, 26).expect("a time inside the id range"));
            };
            assert!(
                !ground(59).holds(&chained(completion(bound))),
                "a completion bound to another task"
            );
            let handled = |event: &mut Event| event.status = EventStatus::Handled;
            assert!(
                !ground(59).holds(&chained(completion(handled))),
                "a handled event of the correlation"
            );
            assert!(ground(63).holds(&unlisted()), "67 entries");
            let serving_a_goal = |extra| rows(Serves::Goal, extra);
            assert!(
                !ground(62).holds(&serving_a_goal(settled())),
                "64 entries of a task that serves no finding"
            );
            assert!(
                ground(63).holds(&serving_a_goal(settled())),
                "65 entries of a task that serves no finding"
            );
            let absent = {
                let held = chained(settled());
                let rows = held.records().values().map(Versioned::record);
                snapshot(
                    rows.filter(|row| row.key() != Key::Task(task()))
                        .cloned()
                        .collect(),
                )
            };
            assert!(
                !ground(63).holds(&absent),
                "a state that holds no row of the task"
            );
        }

        #[test]
        fn the_protected_check_fails_by_a_disputed_result_of_a_link_that_the_chain_reads() {
            let passing: [Judged; 3] = [
                Box::new(|_, _| ()),
                Box::new(|scopes, claim| {
                    unread(&mut scopes[0]);
                    claim.state = ClaimState::Disputed;
                }),
                Box::new(|scopes, claim| {
                    unread(&mut scopes[1]);
                    claim.state = ClaimState::Disputed;
                }),
            ];
            for (at, edit) in passing.into_iter().enumerate() {
                assert!(protected(&judging(edit), task()), "snapshot {at}");
            }
            let disputed: Judged = Box::new(|_, claim| claim.state = ClaimState::Disputed);
            assert!(!protected(&judging(disputed), task()));
        }

        #[test]
        fn the_protected_check_fails_a_task_that_the_snapshot_does_not_hold() {
            let held = judging(Box::new(|_, _| ()));
            assert!(protected(&held, task()));
            let absent = TaskId::mint(START, 26).expect("a time inside the id range");
            assert!(!protected(&held, absent));
        }

        #[test]
        fn admitted_fails_a_mark_or_a_bind_by_its_absent_row() {
            let [mark, bind] = marks();
            let sent = Key::Operation(operation().id);
            let bound = Key::Event(event(4, "k1").id);
            for key in [sent.clone(), Key::Task(task())] {
                let held = lacking(&key);
                let failed = concerns(&admitted(&mark, &held));
                assert_eq!(failed, [("admitted.mark", Concern::Key(sent.clone()))]);
                assert_eq!(concerns(&admitted(&bind, &held)), []);
            }
            let held = lacking(&bound);
            let failed = concerns(&admitted(&bind, &held));
            assert_eq!(failed, [("admitted.bind", Concern::Key(bound.clone()))]);
            assert_eq!(concerns(&admitted(&mark, &held)), []);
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

        #[test]
        fn woke_fails_a_task_that_a_settlement_leaves_asleep_and_a_put_that_wakes_no_task() {
            use tod_core::records::TaskState;

            let other = TaskId::mint(START, 7).expect("an id");
            let held = |id: TaskId, state: TaskState, woken: bool| {
                let mut held = Task::new(id, Serves::Goal, scope(), home(), START);
                (held.state, held.woken) = (state, woken);
                held
            };
            let rows = |state: WaitState, tasks: &[(&Task, u64)]| {
                let wait = Versioned::new(Record::Wait(wait(state)), 1);
                let tasks = tasks
                    .iter()
                    .map(|(task, version)| Versioned::new(Record::Task((*task).clone()), *version));
                let records = std::iter::once(wait).chain(tasks);
                Snapshot::new(START, records, Vec::new(), Vec::new())
            };
            let fails = |clause: &'static str, id: TaskId| (clause, Concern::Key(Key::Task(id)));
            let bystander = held(other, TaskState::Pending, false);
            for state in [TaskState::Waiting, TaskState::Running] {
                let ahead = held(task(), state, false);
                let behind = wakes(&ahead);
                let before = rows(WaitState::Open, &[(&ahead, 1), (&bystander, 1)]);
                for settled in [WaitState::Completed, WaitState::TimedOut] {
                    let after = rows(settled, &[(&behind, 2), (&bystander, 1)]);
                    let tally = woke(&before, &after);
                    assert_eq!((concerns(&tally), tally.premise_count("woke")), (vec![], 1));
                }
                let asleep = rows(WaitState::Completed, &[(&ahead, 1), (&bystander, 1)]);
                let failed = concerns(&woke(&before, &asleep));
                assert_eq!(failed, [fails("woke.task", task())], "{state:?}");
                let stray = rows(WaitState::Completed, &[(&behind, 2), (&bystander, 2)]);
                let failed = concerns(&woke(&before, &stray));
                assert_eq!(failed, [fails("woke.put", other)], "{state:?}");
            }
            let kept = [
                (TaskState::Pending, false),
                (TaskState::Running, true),
                (TaskState::Done, false),
            ];
            for (state, woken) in kept {
                let ahead = held(task(), state, woken);
                let before = rows(WaitState::Open, &[(&ahead, 1)]);
                let tally = woke(&before, &rows(WaitState::TimedOut, &[(&ahead, 1)]));
                assert_eq!((concerns(&tally), tally.premise_count("woke")), (vec![], 1));
                let again = woke(&before, &rows(WaitState::TimedOut, &[(&ahead, 2)]));
                assert_eq!(concerns(&again), [fails("woke.put", task())], "{state:?}");
            }
            let open = rows(WaitState::Open, &[(&bystander, 1)]);
            let unsettled = woke(&open, &rows(WaitState::Open, &[(&bystander, 2)]));
            assert_eq!(
                (concerns(&unsettled), unsettled.premise_count("woke")),
                (vec![], 0)
            );
            let born = rows(WaitState::Completed, &[(&bystander, 2)]);
            assert_eq!(woke(&snapshot(Vec::new()), &born).premise_count("woke"), 0);
        }

        #[test]
        fn found_reports_a_sent_request_a_stored_wait_and_a_settled_operation_under_the_held_lease()
        {
            use tod_core::records::{OperationState, WorkerId};

            use super::super::found;
            use crate::ports::Found;

            let token = FencingToken::new(3).expect("a token");
            let leased = |token: FencingToken| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                held.fencing_token = token;
                held.lease_holder = Some(WorkerId::mint(START, 5).expect("an id"));
                held.lease_expires_at = Some(START);
                Record::Task(held)
            };
            let sent = |state: OperationState| {
                let mut sent = operation();
                sent.state = state;
                Record::Operation(sent)
            };
            let request = Verb::RequestEffect(to(0));
            let register = Verb::RegisterWait(correlation());
            let dispatch = Verb::Dispatch(operation().id);
            let asked = |view: &Snapshot, verb: &Verb| found(view, task(), token, verb);
            let scoped = |mut records: Vec<Record>, edit: fn(&mut Scope)| {
                let mut near = granting(scope());
                edit(&mut near);
                records.extend([Record::Scope(near), Record::Scope(granting(root()))]);
                snapshot(records)
            };
            let granted = |records: Vec<Record>| scoped(records, |_| ());
            let intended = granted(vec![leased(token), sent(OperationState::Intended)]);
            for verb in [&request, &register, &dispatch] {
                assert_eq!(asked(&intended, verb), None, "{verb:?}");
            }
            let narrowed: fn(&mut Scope) = |scope| scope.authority = Authority::empty();
            let paused: fn(&mut Scope) = |scope| scope.paused_at = Some(START);
            for state in [OperationState::Intended, OperationState::Dispatched] {
                let rows = || vec![leased(token), sent(state)];
                for edit in [narrowed, paused] {
                    let denied = asked(&scoped(rows(), edit), &dispatch);
                    assert_eq!(denied, Some(Found::Denied), "{state:?}");
                }
                let unresolved = asked(&snapshot(rows()), &dispatch);
                assert_eq!(unresolved, Some(Found::Denied), "{state:?}");
            }
            let past = [
                OperationState::Dispatched,
                OperationState::Confirmed,
                OperationState::Failed,
                OperationState::Unknown,
            ];
            for state in past {
                let timed_out = Record::Wait(wait(WaitState::TimedOut));
                let held = granted(vec![leased(token), sent(state), timed_out]);
                assert_eq!(asked(&held, &request), Some(Found::Sent), "{state:?}");
                let settled = state != OperationState::Dispatched;
                let settled = settled.then_some(Found::Settled(state));
                assert_eq!(asked(&held, &dispatch), settled, "{state:?}");
                let unsent = scoped(vec![leased(token), sent(state)], narrowed);
                let kept = settled.or(Some(Found::Denied));
                assert_eq!(asked(&unsent, &dispatch), kept, "{state:?}");
                let stored = Some(Found::Stored(WaitState::TimedOut));
                assert_eq!(asked(&held, &register), stored);
                let next = FencingToken::new(4).expect("a token");
                let taken = snapshot(vec![leased(next), sent(state)]);
                assert_eq!(asked(&taken, &request), None, "another token");
                assert_eq!(asked(&snapshot(vec![sent(state)]), &request), None);
            }
            let mut released = Task::new(task(), Serves::Goal, scope(), home(), START);
            released.fencing_token = token;
            let unheld = vec![Record::Task(released), sent(OperationState::Confirmed)];
            assert_eq!(asked(&snapshot(unheld), &request), None, "no lease holder");
        }

        #[test]
        fn finished_fails_a_commit_that_no_state_admits_and_a_counted_row_past_the_room_left_unread()
         {
            use tod_core::ports::record_store::{IndexEntry, RecordKind};

            use super::super::{counted, finished};
            use crate::ports::{Asked, Reading, Window};

            let verb = Verb::CommitStep {
                then: super::StepEnd::Finish,
                handled: Vec::new(),
                waits: Vec::new(),
                destinations: Vec::new(),
            };
            let mark = Mark {
                slot: SlotId(0),
                verb,
                lease: Some(Lease::new(task(), FencingToken::INITIAL, START)),
            };
            let view = judging(Box::new(|_, _| ()));
            let rows = counted(&view, task()).expect("the view passes the protected check");
            let kinds: Vec<_> = rows.iter().map(|(key, _)| key.kind()).collect();
            let (scope, link, claim) = (RecordKind::Scope, RecordKind::Link, RecordKind::Claim);
            assert_eq!(kinds, [scope, scope, link, claim]);
            let disputed = judging(Box::new(|_, claim| claim.state = ClaimState::Disputed));
            assert_eq!(counted(&disputed, task()), None);
            let moved = disputed.records().values().map(|held| {
                let version = 1 + u64::from(matches!(held.record(), Record::Claim(_)));
                Versioned::new(held.record().clone(), version)
            });
            let after = Snapshot::new(START, moved, Vec::new(), Vec::new());
            let window = |passed: bool| {
                Some(Window {
                    passed,
                    refused: true,
                })
            };
            let passing = [rows.clone()];
            let judged = |passed: bool, room: usize, reads: &[Reading]| {
                let views = if passed { &passing[..] } else { &[] };
                concerns(&finished(&mark, &after, window(passed), views, room, reads))
            };
            let at_task = |clause: &'static str| [(clause, Concern::Key(Key::Task(task())))];
            assert_eq!(judged(false, 2, &[]), at_task("admitted.finish"));
            assert_eq!(
                judged(true, 2, &[]),
                [],
                "the moved claim lies inside the room"
            );
            assert_eq!(judged(true, 1, &[]), at_task("reads.room"));
            let by_key = |version: u64| Reading {
                asked: Asked::Row,
                rows: vec![(rows[3].0.clone(), Some(version))],
            };
            assert_eq!(judged(true, 1, &[by_key(1)]), []);
            assert_eq!(judged(true, 1, &[by_key(2)]), at_task("reads.room"));
            let page = Reading {
                asked: Asked::Page(IndexEntry::ResultOf(finding()), None),
                rows: Vec::new(),
            };
            let walked_behind = [by_key(1), page];
            assert_eq!(judged(true, 1, &walked_behind), at_task("reads.room"));
            let passes = finished(&mark, &view, window(false), &[], 0, &[]);
            assert_eq!(
                (concerns(&passes), passes.premise_count("finished")),
                (vec![], 1)
            );
            assert_eq!(concerns(&finished(&mark, &after, None, &[], 0, &[])), []);
        }

        #[test]
        fn counted_takes_the_first_verified_result_of_a_blob_in_key_order() {
            use super::super::counted;

            let view = judging(Box::new(|_, _| ()));
            let rows = counted(&view, task()).expect("the view passes the protected check");
            let held = view.records().get(&rows[3].0).map(Versioned::record);
            let Some(Record::Claim(claim)) = held else {
                panic!("the fourth counted row is the link's verified result");
            };
            for draw in [1, 99] {
                let mut second = claim.clone();
                second.id = ClaimId::mint(START, draw).expect("a time inside the id range");
                let first = Key::Claim(claim.id).min(Key::Claim(second.id));
                let records = view.records().values().map(|held| held.record().clone());
                let both = snapshot(records.chain([Record::Claim(second)]).collect());
                let rows = counted(&both, task()).expect("two verified results of one blob pass");
                assert_eq!((rows.len(), &rows[3].0), (4, &first), "draw {draw}");
            }
        }
    }
}
