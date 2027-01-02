//! The slot context: one simulated worker's kernel handle over its wrapped ports, and the marks around each verb.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::ports::record_store::{PageLimit, Record, RecordStore, TRANSACTION_BOUND, Versioned};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::wiring::Ports;
use tod_core::predicates::{Concern, Snapshot, Tally, Violation};
use tod_core::records::{
    ClaimState, CompartmentId, CorrelationId, DestinationId, EventId, EventStatus, EvidenceRef,
    FencingToken, Key, Link, OperationState, Origin, Scope, ScopeId, Serves, SourceId, Task,
    TaskId, TaskState, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{IntakeHealth, Lease, StepEnd};
use tod_kernel::{Kernel, KernelError, PassKind, RunLimits, Worker, WorkerPass};

use crate::ports::{Engine, Found, Leased, PassMark, Probe, SlotId, Stage, Verb, Window, hold};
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
    /// `refill` drops `hired`.
    hired: Option<Worker>,
}

pub(crate) const fn is_slack(did: &PassKind) -> bool {
    match did {
        PassKind::Idle | PassKind::Quiet => true,
        PassKind::Claimed | PassKind::Started | PassKind::Relayed(_) | PassKind::Ended(_) => false,
    }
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
            hired: None,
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
        self.hired = None;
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

    pub(crate) fn shared_world(&self) -> Arc<World> {
        Arc::clone(&self.shared.world)
    }

    pub(crate) fn ports(&self) -> Ports {
        self.filled.ports.clone()
    }

    pub fn clock(&self) -> Timestamp {
        self.shared.world.slot_time(self.slot)
    }

    /// The slot's wrapped record store, the one its kernel commits through. A role that acts as the host
    /// itself, with a commit that is no kernel verb, calls it; each call takes its grant from the engine as a
    /// verb's does, outside every verb mark.
    pub fn store(&self) -> &Arc<dyn RecordStore> {
        &self.filled.ports.record_store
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

    pub(crate) const fn is_hired(&self) -> bool {
        self.hired.is_some()
    }

    pub(crate) fn hire(&mut self, runner: InMemoryRunner, source: SourceId, limits: RunLimits) {
        self.scans(&source, limits.page);
        self.hired = Worker::new(self.ports(), Arc::new(runner), vec![source], limits).ok();
    }

    pub(crate) fn pass(&mut self, lease: Option<Leased>, kept: &[Leased]) -> Option<WorkerPass> {
        let mut worker = self.hired.take()?;
        let pass = self.marked(lease, kept, || worker.pass());
        self.hired = Some(worker);
        Some(pass)
    }

    pub(crate) fn marked(
        &self,
        lease: Option<Leased>,
        kept: &[Leased],
        run: impl FnOnce() -> WorkerPass,
    ) -> WorkerPass {
        let engine = &self.shared.engine;
        engine.pass(self.slot, PassMark::Start { lease, kept });
        let pass = run();
        let started = pass.did == PassKind::Started;
        let slack = is_slack(&pass.did);
        let mark = PassMark::End {
            started,
            slack,
            renewed: pass.renewed,
            ended: matches!(pass.did, PassKind::Ended(_)),
        };
        engine.pass(self.slot, mark);
        pass
    }

    pub(crate) fn scans(&self, source: &SourceId, page: PageLimit) {
        self.shared.engine.scans(self.slot, source, page);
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
    Step {
        task: TaskId,
        park: bool,
        wait: Option<CorrelationId>,
    },
}

impl Ground {
    #[must_use]
    pub const fn stage(&self) -> Stage {
        match self {
            Self::Unproven(_) => Stage::Protected,
            Self::TooLarge { .. }
            | Self::FinishWithWaits { .. }
            | Self::Walk { .. }
            | Self::Step { .. } => Stage::Size,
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
            Self::Step { task, park, wait } => oversized_step(snapshot, task, park, wait),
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

pub(crate) fn open_wait(snapshot: &Snapshot, task: TaskId, id: Option<CorrelationId>) -> bool {
    let mut open = snapshot
        .waits()
        .filter(|wait| wait.task == task && wait.state == WaitState::Open);
    open.any(|wait| id.is_none_or(|id| wait.correlation_id == id))
}

fn oversized_step(
    snapshot: &Snapshot,
    task: TaskId,
    park: bool,
    wait: Option<CorrelationId>,
) -> bool {
    let task = snapshot.task(task);
    let Some(task) = task.filter(|task| task.state == TaskState::Running) else {
        return false;
    };
    if !park {
        return true;
    }
    if let Some(new) = wait.filter(|&id| snapshot.wait(id).is_none()) {
        return !snapshot.events().any(|event| {
            event.correlation_id == Some(new)
                && event.status == EventStatus::Pending
                && event.compartment == task.compartment
                && event.task.is_none_or(|bound| bound == task.id)
        });
    }
    open_wait(snapshot, task.id, None)
}

/// `grounds` can produce grounds only when `opens(verb)` returns `true`.
#[must_use]
pub const fn opens(verb: &Verb) -> bool {
    match verb {
        Verb::Bind(_)
        | Verb::Dispatch(_)
        | Verb::CommitStep {
            then: StepEnd::Finish,
            ..
        } => true,
        _ => over_bound(verb),
    }
}

#[must_use]
pub const fn over_bound(verb: &Verb) -> bool {
    matches!(verb, Verb::CommitStep { destinations, .. }
        if destinations.len() + 2 > TRANSACTION_BOUND)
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
        (Verb::CommitStep { then, waits, .. }, Some(lease)) => grounds.push(Ground::Step {
            task: lease.task,
            park: *then == StepEnd::Park,
            wait: waits.first().copied(),
        }),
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

/// `wakes` returns the expected task row after one of its waits settles.
#[must_use]
pub fn wakes(task: &Task) -> Task {
    let mut woke = task.clone();
    match task.state {
        TaskState::Waiting => woke.state = TaskState::Pending,
        TaskState::Running => woke.woken = true,
        _ => {}
    }
    woke
}

/// Each wait that moves from `Open` in `before` to `Completed` or `TimedOut` in `after` counts one `woke`
/// premise. Clause `woke.task` fails at the wait's task where its row in `after` differs from `wakes` of its row
/// in `before`. When a wait settles, clause `woke.put` fails at each task in `moved`, unless a settled wait
/// names that task and `wakes` changes its row.
pub fn woke(before: &Snapshot, after: &Snapshot) -> Tally {
    const NAME: &str = "woke";
    let settled = |id| {
        let state = after.wait(id).map(|wait| wait.state);
        matches!(state, Some(WaitState::Completed | WaitState::TimedOut))
    };
    let tasks: Vec<TaskId> = before
        .waits()
        .filter(|wait| wait.state == WaitState::Open && settled(wait.correlation_id))
        .map(|wait| wait.task)
        .collect();
    let count = u64::try_from(tasks.len()).unwrap_or(u64::MAX);
    let premises = BTreeMap::from([(NAME, count)]);
    let mut tally = Tally::new(Vec::new(), premises, BTreeMap::new());
    if tasks.is_empty() {
        return tally;
    }
    let version = |at: &Snapshot, key: &Key| at.records().get(key).map(Versioned::version);
    let keys = before.records().keys().chain(after.records().keys());
    let moved: BTreeSet<TaskId> = keys
        .filter_map(|key| match key {
            Key::Task(id) if version(before, key) != version(after, key) => Some(*id),
            _ => None,
        })
        .collect();
    let mut woken = BTreeSet::new();
    for task in tasks {
        let row = before.task(task);
        if row.map(wakes).as_ref() != after.task(task) {
            fail(&mut tally, NAME, "woke.task", Key::Task(task));
        }
        if row.is_some_and(|row| wakes(row) != *row) {
            woken.insert(task);
        }
    }
    for &id in moved.difference(&woken) {
        fail(&mut tally, NAME, "woke.put", Key::Task(id));
    }
    tally
}

/// `REST_BOUND`, `REST_LEASE_MS` and `REST_LEASES` are the rig's own literals. They match `RESTART_BOUND`,
/// `LEASE_TERM_MS` and `REST_TERMS` of the core. `rests` and `roles::restarts` read `REST_BOUND`.
pub(crate) const REST_BOUND: u32 = 8;
const REST_LEASE_MS: u64 = 30_000;
const REST_LEASES: u64 = 10;
const REST_MS: u64 = REST_LEASES * REST_LEASE_MS;

/// Each task whose `grants_since_step` in `before` is at least `REST_BOUND` counts one `rests` premise when both
/// `grants_since_step` and `fencing_token` are higher in `after`. Clause `rest.early` fails at that task when its
/// row in `before` has no `lease_expires_at`, or when
/// `after.at().as_millis() <= lease_expires_at.as_millis().saturating_add(REST_MS)`.
/// For a `Running` task with `lease_expires_at` set in `after`, a higher `fencing_token` than in `before` fails
/// clause `rest.count` when `after`'s `grants_since_step` differs from `before`'s
/// `grants_since_step.saturating_add(1)`.
/// For a task with `lease_expires_at` set in `before` that is `Running` with `lease_expires_at` set in `after`
/// under a higher `fencing_token`, clause `grant.short` fails when `after`'s `lease_expires_at` is below
/// `before`'s plus an offset, or when that sum exceeds `u64::MAX`. The offset is `REST_MS + REST_LEASE_MS + 1`
/// where `before`'s `grants_since_step` is at least `REST_BOUND`, else `REST_LEASE_MS + 1` where `lease_holder`
/// differs between the two rows, else 0. A task that fails `rest.early` skips `grant.short`.
/// `lease.long` fails at each `Running` task of `after` whose `lease_expires_at` is later than `after.at()` plus
/// `REST_LEASE_MS`.
pub fn rests(before: &Snapshot, after: &Snapshot) -> Tally {
    const NAME: &str = "rests";
    let mut tally = rule(NAME, false);
    let mut miscounts = Tally::default();
    let mut terms = Tally::default();
    let early =
        |expiry: Timestamp| after.at().as_millis() <= expiry.as_millis().saturating_add(REST_MS);
    for row in before.tasks() {
        let later = after.task(row.id);
        let Some(later) = later.filter(|later| later.fencing_token > row.fencing_token) else {
            continue;
        };
        let counted = later.grants_since_step > row.grants_since_step;
        let at_bound = counted && row.grants_since_step >= REST_BOUND;
        if at_bound {
            tally = tally.join(rule(NAME, true));
        }
        if at_bound && row.lease_expires_at.is_none_or(early) {
            fail(&mut tally, NAME, "rest.early", Key::Task(row.id));
        } else if short(row, later) {
            fail(&mut terms, NAME, "grant.short", Key::Task(row.id));
        }
        let miscounted = later.grants_since_step != row.grants_since_step.saturating_add(1);
        if miscounted && leased(later).is_some() {
            fail(&mut miscounts, NAME, "rest.count", Key::Task(row.id));
        }
    }
    let latest = after.at().as_millis().saturating_add(REST_LEASE_MS);
    for row in after.tasks() {
        if leased(row).is_some_and(|expiry| expiry.as_millis() > latest) {
            fail(&mut terms, NAME, "lease.long", Key::Task(row.id));
        }
    }
    tally.join(miscounts).join(terms)
}

fn leased(row: &Task) -> Option<Timestamp> {
    row.lease_expires_at
        .filter(|_| row.state == TaskState::Running)
}

/// Returns `true`, which fails `grant.short`, when the granted expiry in `later` falls below the floor that `rests`
/// defines for `row`.
fn short(row: &Task, later: &Task) -> bool {
    let Some((earlier, granted)) = row.lease_expires_at.zip(leased(later)) else {
        return false;
    };
    let owed = if row.grants_since_step >= REST_BOUND {
        REST_MS + REST_LEASE_MS + 1
    } else if row.lease_holder != later.lease_holder {
        REST_LEASE_MS + 1
    } else {
        0
    };
    let floor = earlier.as_millis().checked_add(owed);
    floor.is_none_or(|floor| granted.as_millis() < floor)
}

/// Clause `lease.floor` reads each `Running` task with `lease_expires_at` set in `after` and a row in `before`, where
/// `fencing_token` is higher in `after`, or where `before`'s `lease_expires_at` is set and differs from `after`'s.
/// `lease.floor` records a violation for a task it reads when `after`'s `lease_expires_at` is below `opened` plus
/// `REST_LEASE_MS`, or when that sum exceeds `u64::MAX`.
/// `opened` is `World::store_time` at the start mark of the `Claim` verb or the pass that applied the change. The kernel
/// reads the same clock at or after that mark, so `opened` is a lower bound of the kernel's reading. `lease.floor` accepts
/// an expiry that is short by at most the clock's advance between the mark and that reading.
/// The returned `Tally` records `lease.floor` violations alone.
pub fn lease_floor(before: &Snapshot, after: &Snapshot, opened: Timestamp) -> Tally {
    const NAME: &str = "lease_floor";
    let mut tally = Tally::default();
    let floor = opened.as_millis().checked_add(REST_LEASE_MS);
    for later in after.tasks() {
        let Some((row, expiry)) = before.task(later.id).zip(leased(later)) else {
            continue;
        };
        let moved = row.lease_expires_at.is_some_and(|held| held != expiry);
        let written = later.fencing_token > row.fencing_token || moved;
        if written && floor.is_none_or(|floor| expiry.as_millis() < floor) {
            fail(&mut tally, NAME, "lease.floor", Key::Task(later.id));
        }
    }
    tally
}

/// With `in_pass` set, each wait that is `Open` in `before` and `TimedOut` in `after` counts one `timeouts` premise.
/// Clause `timeout.unread` fails at such a wait when `answered` returns a time below the wait's `deadline`, `after` holds
/// no event with the wait's `correlation_id`, and `after.at()` is below `deadline` plus `REST_LEASE_MS`, a sum that
/// saturates at `u64::MAX`.
/// `answered` maps a wait's `correlation_id` to the store's time at the first push that names the wait at a source of the
/// pass's worker, one ahead of the wait's registration included, and to `None` where no push up to `after` names it there.
/// A later push leaves that time as it is.
/// With `in_pass` clear, `timeouts` returns an empty `Tally`.
pub fn timeouts(
    in_pass: bool,
    before: &Snapshot,
    after: &Snapshot,
    answered: impl Fn(CorrelationId) -> Option<Timestamp>,
) -> Tally {
    const NAME: &str = "timeouts";
    if !in_pass {
        return Tally::default();
    }
    let mut tally = rule(NAME, false);
    for wait in before.waits().filter(|wait| wait.state == WaitState::Open) {
        let id = wait.correlation_id;
        let later = after.wait(id).map(|later| later.state);
        if later != Some(WaitState::TimedOut) {
            continue;
        }
        tally = tally.join(rule(NAME, true));
        let ahead = answered(id).is_some_and(|at| at < wait.deadline);
        let stored = || after.events().any(|event| event.correlation_id == Some(id));
        let end = wait.deadline.as_millis().saturating_add(REST_LEASE_MS);
        if ahead && after.at().as_millis() < end && !stored() {
            fail(&mut tally, NAME, "timeout.unread", Key::Wait(id));
        }
    }
    tally
}

pub fn pass_fence(
    held: Option<Leased>,
    guards: &[Leased],
    before: &Snapshot,
    after: &Snapshot,
) -> Tally {
    const NAME: &str = "pass_fence";
    let stands = |held: &Leased| before.task(held.0).map(|row| row.fencing_token) == Some(held.1);
    let Some(lease) = held.filter(stands) else {
        return rule(NAME, false);
    };
    let mut tally = rule(NAME, true);
    for (task, _) in guards.iter().filter(|guard| **guard != lease) {
        fail(&mut tally, NAME, "fence.other", Key::Task(*task));
    }
    if guards.is_empty() && owes_guard(lease.0, before, after) {
        fail(&mut tally, NAME, "fence.owed", Key::Task(lease.0));
    }
    tally
}

fn owes_guard(task: TaskId, before: &Snapshot, after: &Snapshot) -> bool {
    let rows = before.task(task).zip(after.task(task));
    let row_owes = rows.is_some_and(|(held, later)| {
        let mut read = held.clone();
        read.exposed |= later.exposed;
        read.read_private |= later.read_private;
        let same_or_excused = *later == read || *later == wakes(held);
        held.state == TaskState::Running
            && later.fencing_token == held.fencing_token
            && !same_or_excused
    });
    let mut waits = after.waits().filter(|wait| wait.task == task);
    let mut sends = after
        .operations()
        .filter(|sent| sent.task == task && sent.state == OperationState::Dispatched);
    let intended = |id| {
        let row = before.operation(id);
        row.is_some_and(|row| row.state == OperationState::Intended)
    };
    row_owes
        || waits.any(|wait| before.wait(wait.correlation_id).is_none())
        || sends.any(|sent| intended(sent.id))
}

pub fn finished(mark: &Mark, window: Option<Window>) -> Tally {
    const NAME: &str = "finished";
    let mut tally = rule(NAME, true);
    if let Some(lease) = &mark.lease
        && window.is_some_and(|window| !window.passed)
    {
        fail(&mut tally, NAME, "admitted.finish", Key::Task(lease.task));
    }
    tally
}

#[must_use]
pub const fn watched(verb: &Verb) -> bool {
    matches!(
        verb,
        Verb::RequestEffect(_) | Verb::RegisterWait(_) | Verb::Dispatch(_)
    )
}

/// `found` models the kernel's answer to `verb` for `task` under `token` using `view`. The task's row must be
/// well-formed, have a lease holder and hold the granted `token`. A `Dispatch` reads the kernel's admission of
/// a send.
#[must_use]
pub fn found(view: &Snapshot, task: TaskId, token: FencingToken, verb: &Verb) -> Option<Found> {
    let granted = (1..u64::MAX).contains(&token.get());
    let held = view.task(task).filter(|held| {
        granted
            && held.fencing_token == token
            && held.lease_holder.is_some()
            && held.is_well_formed()
    })?;
    match verb {
        Verb::RequestEffect(to) => {
            let mut ours = view
                .operations()
                .filter(|op| op.task == task && op.destination == *to);
            ours.any(|op| op.state != OperationState::Intended)
                .then_some(Found::Sent)
        }
        Verb::RegisterWait(id) => {
            let stored = view.wait(*id).filter(|wait| wait.task == task);
            stored.map(|wait| Found::Stored(wait.state))
        }
        Verb::Dispatch(id) => {
            let operation = view.operation(*id);
            let operation =
                operation.filter(|op| op.task == task && op.compartment == held.compartment)?;
            match operation.state {
                OperationState::Intended | OperationState::Dispatched => {
                    blocked(view, held, &operation.destination).then_some(Found::Denied)
                }
                settled @ (OperationState::Confirmed
                | OperationState::Failed
                | OperationState::Unknown) => Some(Found::Settled(settled)),
            }
        }
        _ => None,
    }
}

fn blocked(view: &Snapshot, task: &Task, to: &DestinationId) -> bool {
    let barred = |scope: &&Scope| scope.paused_at.is_some() || !scope.authority.can_publish(to);
    let chain = chain(view, task.scope);
    store_paused(view)
        || chain.is_none_or(|chain| chain.iter().any(barred))
        || (task.exposed && task.read_private)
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
            Ground, Mark, admitted, commit_step, grounds, opens, protected, registration,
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
        fn a_step_over_the_bound_opens_a_ground_that_holds_beside_a_running_task_and_a_park_s_witness()
         {
            use super::StepEnd::{Continue, Park};
            use tod_core::records::TaskState::{Cancelled, Pending, Running};
            let lease = step_mark(&[]).lease;
            let ground = |then, waits: Vec<CorrelationId>| {
                let verb = |count| Verb::CommitStep {
                    then,
                    handled: Vec::new(),
                    waits: waits.clone(),
                    destinations: vec![to(0); count],
                };
                assert!(!opens(&verb(62)));
                assert!(opens(&verb(63)));
                assert!(opens(&verb(crate::plan_tasks::BULK)));
                let absent = snapshot(Vec::new());
                let found = grounds(&verb(63), lease.as_ref(), &absent, true);
                let [step] = <[Ground; 1]>::try_from(found).expect("one ground of the step");
                assert_eq!(step.stage(), crate::ports::Stage::Size);
                step
            };
            let continuing = &ground(Continue, Vec::new());
            let park = &ground(Park, Vec::new());
            let naming = &ground(Park, vec![correlation()]);
            let later = CorrelationId::mint(START, 27).expect("a time inside the id range");
            let two = ground(Park, vec![correlation(), later]);
            assert_eq!(two, *naming, "the first wait that the step names");
            let beside = |state, extra: Vec<Record>| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                held.state = state;
                snapshot([Record::Task(held)].into_iter().chain(extra).collect())
            };
            let running = |extra| beside(Running, extra);
            let stored = |state| vec![Record::Wait(wait(state))];
            let completion = |edit: fn(&mut Event)| {
                let mut event = event(100, "completion");
                event.correlation_id = Some(correlation());
                edit(&mut event);
                vec![Record::Event(event)]
            };
            let handled = completion(|event| event.status = EventStatus::Handled);
            let apart = completion(|event| event.compartment = CompartmentId::of(root()));
            let open = || stored(WaitState::Open);
            let table = [
                (continuing, running(Vec::new()), true),
                (continuing, beside(Pending, Vec::new()), false),
                (continuing, snapshot(Vec::new()), false),
                (park, running(open()), true),
                (park, running(Vec::new()), false),
                (park, running(stored(WaitState::Completed)), false),
                (park, beside(Cancelled, open()), false),
                (naming, running(Vec::new()), true),
                (naming, running(handled), true),
                (naming, running(apart), true),
                (naming, running(completion(|_| ())), false),
                (naming, running(stored(WaitState::TimedOut)), false),
            ];
            for (row, (ground, state, holds)) in table.iter().enumerate() {
                assert_eq!(ground.holds(state), *holds, "row {row}: {ground:?}");
            }
            assert!(naming.holds(&running(open())), "the named wait is open");
            let other = || TaskId::mint(START, 26).expect("a time inside the id range");
            let mut foreign = wait(WaitState::Open);
            foreign.task = other();
            let foreign = running(vec![Record::Wait(foreign)]);
            assert!(!park.holds(&foreign), "an open wait of another task");
            let unbound = running(completion(|event| event.task = None));
            assert!(!naming.holds(&unbound), "an unbound completion");
            let mut bound = event(100, "completion");
            bound.correlation_id = Some(correlation());
            bound.task = Some(other());
            let bound = running(vec![Record::Event(bound)]);
            assert!(naming.holds(&bound), "a completion bound to another task");
            let plain = running(completion(|event| event.correlation_id = None));
            assert!(
                naming.holds(&plain),
                "a pending event with no correlation id"
            );
            let mut second = wait(WaitState::Open);
            second.correlation_id =
                CorrelationId::mint(START, 27).expect("a time inside the id range");
            let mut beside_it = completion(|_| ());
            beside_it.push(Record::Wait(second));
            let beside_it = running(beside_it);
            assert!(park.holds(&beside_it), "the task's other open wait");
            assert!(
                !naming.holds(&beside_it),
                "a completion beside another open wait"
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
            use tod_core::records::TaskState::{Done, Pending, Running, Waiting};
            use tod_core::records::WaitState::{Cancelled, Completed, Open, TimedOut};

            use super::super::woke;
            let other = TaskId::mint(START, 30).expect("a time inside the id range");
            let row = |id, state, woken| {
                let mut held = Task::new(id, Serves::Goal, scope(), home(), START);
                (held.state, held.woken) = (state, woken);
                held
            };
            let by = row(other, Pending, false);
            let at = |state, wait_at, (held, held_at): (&Task, u64), by_at| {
                let wait = Versioned::new(Record::Wait(wait(state)), wait_at);
                let task = Versioned::new(Record::Task(held.clone()), held_at);
                let rows = [wait, task, Versioned::new(Record::Task(by.clone()), by_at)];
                Snapshot::new(START, rows, Vec::new(), Vec::new())
            };
            let judge = |from: &Snapshot, to: &Snapshot| {
                let tally = woke(from, to);
                (concerns(&tally), tally.premises["woke"])
            };
            let own = Concern::Key(Key::Task(task()));
            let theirs = Concern::Key(Key::Task(other));
            let woken = [
                (row(task(), Waiting, false), row(task(), Pending, false)),
                (row(task(), Running, false), row(task(), Running, true)),
            ];
            for (asleep, awake) in &woken {
                let from = at(Open, 1, (asleep, 1), 1);
                for settled in [Completed, TimedOut] {
                    assert_eq!(judge(&from, &at(settled, 2, (awake, 2), 1)), (vec![], 1));
                    let left = judge(&from, &at(settled, 2, (asleep, 1), 1));
                    assert_eq!(left, (vec![("woke.task", own.clone())], 1));
                    let wide = judge(&from, &at(settled, 2, (awake, 2), 2));
                    assert_eq!(wide, (vec![("woke.put", theirs.clone())], 1));
                    let mut odd = awake.clone();
                    odd.exposed = !odd.exposed;
                    let off = judge(&from, &at(settled, 2, (&odd, 2), 1));
                    assert_eq!(off, (vec![("woke.task", own.clone())], 1));
                }
            }
            let mut far = wait(Open);
            far.correlation_id = CorrelationId::mint(START, 31).expect("an id");
            far.task = other;
            let two = |state, version, (held, by): (&Task, &Task)| {
                let mut theirs = far.clone();
                theirs.state = state;
                let rows = [Record::Wait(wait(state)), Record::Wait(theirs)];
                let rows = rows
                    .into_iter()
                    .chain([held, by].map(|row| Record::Task(row.clone())));
                let rows = rows.map(|row| Versioned::new(row, version));
                Snapshot::new(START, rows, Vec::new(), Vec::new())
            };
            let (asleep, awake) = (row(other, Waiting, false), row(other, Pending, false));
            let from = two(Open, 1, (&woken[0].0, &asleep));
            let both = judge(&from, &two(Completed, 2, (&woken[0].1, &awake)));
            assert_eq!(both, (vec![], 2), "two settlements in one change");
            let unwoken = [(Pending, false), (Running, true), (Done, false)];
            for held in unwoken.map(|(state, woken)| row(task(), state, woken)) {
                let from = at(Open, 1, (&held, 1), 1);
                assert_eq!(judge(&from, &at(Completed, 2, (&held, 1), 1)), (vec![], 1));
                let put = judge(&from, &at(Completed, 2, (&held, 2), 1));
                assert_eq!(put, (vec![("woke.put", own.clone())], 1));
            }
            let asleep = &woken[0].0;
            let from = at(Open, 1, (asleep, 1), 1);
            let rows = from.records().values().cloned();
            let rows = rows.filter(|row| row.record().key() != Key::Task(other));
            let alone = Snapshot::new(START, rows, Vec::new(), Vec::new());
            let born = judge(&alone, &at(Completed, 2, (&woken[0].1, 2), 1));
            assert_eq!(
                born,
                (vec![("woke.put", theirs.clone())], 1),
                "a task row that the change creates"
            );
            let unsettled = judge(&from, &at(Open, 1, (asleep, 2), 2));
            assert_eq!(unsettled, (vec![], 0), "a change that settles no wait");
            let cancelled = judge(&from, &at(Cancelled, 2, (asleep, 2), 1));
            assert_eq!(cancelled, (vec![], 0), "a change that cancels the wait");
            let settled = at(Completed, 1, (asleep, 1), 1);
            let again = judge(&settled, &at(Completed, 2, (asleep, 1), 1));
            assert_eq!(
                again,
                (vec![], 0),
                "a change that stores a wait already settled"
            );
        }

        #[test]
        fn pass_fence_excuses_two_facts_and_judges_the_held_task_alone() {
            use tod_core::records::OperationState::Dispatched;
            use tod_core::records::TaskState::{Running, Waiting};

            use super::super::pass_fence;
            let other = TaskId::mint(START, 30).expect("a time inside the id range");
            let [lease, theirs] = [task(), other].map(|id| (id, FencingToken::INITIAL));
            let row = |state, exposed, read_private| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                (held.state, held.exposed, held.read_private) = (state, exposed, read_private);
                held
            };
            let moved = |held: &Task| {
                let mut later = held.clone();
                later.lease_expires_at = Some(START);
                later
            };
            let at = |held: &Task| vec![Record::Task(held.clone())];
            let judge = |guards: &[(TaskId, FencingToken)], from, to| {
                let tally = pass_fence(Some(lease), guards, &snapshot(from), &snapshot(to));
                (concerns(&tally), tally.premise_count("pass_fence"))
            };
            let fails = |clause, id| (vec![(clause, Concern::Key(Key::Task(id)))], 1);
            let (passes, owed) = ((vec![], 1), fails("fence.owed", task()));

            let plain = row(Running, false, false);
            for (exposed, read_private) in [(true, false), (false, true), (true, true)] {
                let read = row(Running, exposed, read_private);
                assert_eq!(judge(&[], at(&plain), at(&read)), passes, "{read:?}");
                assert_eq!(judge(&[], at(&read), at(&plain)), owed, "{read:?} cleared");
                let wide = judge(&[], at(&plain), at(&moved(&read)));
                assert_eq!(wide, owed, "{read:?} and an expiry");
            }
            let asleep = row(Waiting, false, false);
            assert_eq!(judge(&[], at(&asleep), at(&moved(&asleep))), passes);
            let mut raised = plain.clone();
            raised.fencing_token = lease.1.successor().expect("a next token");
            assert_eq!(judge(&[], at(&plain), at(&raised)), passes);
            let next = [(task(), raised.fencing_token)];
            assert_eq!(judge(&next, at(&raised), at(&raised)), (vec![], 0));
            assert_eq!(
                judge(&next, at(&plain), at(&plain)),
                fails("fence.other", task())
            );
            let second = judge(&[lease, theirs], at(&plain), at(&plain));
            assert_eq!(second, fails("fence.other", other));

            for (id, end) in [(task(), &owed), (other, &passes)] {
                let (mut wait, mut sent) = (wait(WaitState::Open), operation());
                (wait.task, sent.task) = (id, id);
                let with = |record| vec![Record::Task(plain.clone()), record];
                let put = judge(&[], at(&plain), with(Record::Wait(wait)));
                assert_eq!(&put, end, "a new wait of {id:?}");
                let intended = with(Record::Operation(sent.clone()));
                sent.state = Dispatched;
                let dispatched = with(Record::Operation(sent));
                assert_eq!(
                    judge(&[], at(&plain), dispatched.clone()),
                    passes,
                    "insert {id:?}"
                );
                let mark = judge(&[], intended, dispatched);
                assert_eq!(&mark, end, "a mark of {id:?}");
            }
        }

        #[test]
        fn the_rig_s_figures_of_a_rest_equal_the_core_s_at_the_bound() {
            use tod_core::verbs::{LEASE_TERM_MS, REST_TERMS, RESTART_BOUND, rest_ms};

            use super::super::{REST_BOUND, REST_LEASE_MS, REST_LEASES};
            let rig = (REST_BOUND, REST_LEASE_MS, REST_LEASES);
            assert_eq!(rig, (RESTART_BOUND, LEASE_TERM_MS, REST_TERMS));
            assert_eq!(REST_LEASES * REST_LEASE_MS, rest_ms(REST_BOUND));
        }

        #[test]
        fn rests_fails_a_grant_at_the_bound_up_to_ten_lease_terms_past_the_earlier_expiry() {
            use tod_core::records::Timestamp;

            use super::super::rests;
            let time = |ms| Timestamp::from_millis(START.as_millis() + ms);
            let row = |(count, token), expiry| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                (held.grants_since_step, held.lease_expires_at) = (count, expiry);
                held.fencing_token = FencingToken::new(token).expect("a token");
                Versioned::new(Record::Task(held), token)
            };
            let expiry = 30_000;
            let judge = |held: Option<u64>, from, to, late: u64| {
                let from = [row(from, held.map(time))];
                let to = [row(to, Some(time(late + 30_000)))];
                let before = Snapshot::new(START, from, Vec::new(), Vec::new());
                let after = Snapshot::new(time(late), to, Vec::new(), Vec::new());
                let tally = rests(&before, &after);
                (concerns(&tally), tally.premises["rests"])
            };
            let early = (vec![("rest.early", Concern::Key(Key::Task(task())))], 1);
            let (passes, unjudged) = ((vec![], 1), (vec![], 0));
            let table = [
                ("at the rest's end", 8, (9, 5), 300_000, &early),
                ("behind the rest", 8, (9, 5), 300_001, &passes),
                ("a second rest's end", 9, (10, 5), 300_000, &early),
                ("behind a second rest", 9, (10, 5), 300_001, &passes),
                ("below the bound", 7, (8, 5), 1, &unjudged),
                ("the token alone rose", 8, (8, 5), 1, &unjudged),
                ("the count alone rose", 8, (9, 4), 1, &unjudged),
            ];
            for (leg, count, to, past, end) in table {
                let found = judge(Some(expiry), (count, 4), to, expiry + past);
                assert_eq!(found, *end, "{leg}");
            }
            let none = judge(None, (8, 4), (9, 5), 600_000);
            assert_eq!(none, early, "no earlier expiry, at a time past 300,000 ms");
            let far = Timestamp::from_millis(u64::MAX - 100_000);
            let last = Timestamp::from_millis(u64::MAX - 1);
            let from = [row((8, 4), Some(far))];
            let to = [row((9, 5), Some(Timestamp::from_millis(u64::MAX)))];
            let before = Snapshot::new(far, from, Vec::new(), Vec::new());
            let after = Snapshot::new(last, to, Vec::new(), Vec::new());
            let tally = rests(&before, &after);
            let found = (concerns(&tally), tally.premises["rests"]);
            assert_eq!(found, early, "a rest that ends past the largest time");
        }

        #[test]
        fn rests_judges_each_task_and_names_an_early_grant_ahead_of_a_miscounted_one() {
            use tod_core::records::{TaskState, Timestamp};

            use super::super::rests;
            let ids = [1, 2, 3].map(|nth| TaskId::mint(START, nth).expect("an id"));
            assert!(ids.is_sorted());
            let row = |nth: usize, count, token| {
                let mut held = Task::new(ids[nth], Serves::Goal, scope(), home(), START);
                (held.state, held.grants_since_step) = (TaskState::Running, count);
                held.fencing_token = FencingToken::new(token).expect("a token");
                held.lease_expires_at = Some(Timestamp::from_millis(START.as_millis() + 1));
                Versioned::new(Record::Task(held), token)
            };
            let view = |rows| Snapshot::new(START, rows, Vec::new(), Vec::new());
            let before = view([row(0, 3, 4), row(1, 3, 4), row(2, 8, 4)]);
            let after = view([row(0, 3, 4), row(1, 3, 5), row(2, 9, 5)]);
            let tally = rests(&before, &after);
            let key = |nth: usize| Concern::Key(Key::Task(ids[nth]));
            let ends = vec![("rest.early", key(2)), ("rest.count", key(1))];
            assert_eq!((concerns(&tally), tally.premises["rests"]), (ends, 1));
        }

        #[test]
        fn rests_fails_a_grant_that_does_not_raise_the_count_by_one() {
            use tod_core::records::TaskState::{Cancelled, Pending, Running};
            use tod_core::records::{TaskState, Timestamp};

            use super::super::rests;
            type Held = (TaskState, u32, u64, Option<u64>);
            const EXPIRY: Option<u64> = Some(30_000);
            const RESTED: u64 = 330_001;
            const LATER: Option<u64> = Some(RESTED + 30_000);
            let time = |ms| Timestamp::from_millis(START.as_millis() + ms);
            let view = |now, version, (state, count, token, expiry): Held| {
                let mut held = Task::new(task(), Serves::Goal, scope(), home(), START);
                (held.state, held.grants_since_step) = (state, count);
                held.fencing_token = FencingToken::new(token).expect("a token");
                held.lease_expires_at = expiry.map(time);
                let row = Versioned::new(Record::Task(held), version);
                Snapshot::new(time(now), [row], Vec::new(), Vec::new())
            };
            let pending = |count| (Pending, count, 4, None);
            let running = |count| (Running, count, 4, EXPIRY);
            let granted = |count| (Running, count, 5, LATER);
            let miss = Some("rest.count");
            let table = [
                ("a grant", pending(3), granted(4), None, 0),
                ("the count left", pending(3), granted(3), miss, 0),
                ("two added", pending(3), granted(5), miss, 0),
                ("the count set to 0", pending(3), granted(0), miss, 0),
                ("a cancel", running(3), (Cancelled, 3, 5, EXPIRY), None, 0),
                ("a renewal", running(3), (Running, 3, 4, LATER), None, 0),
                ("no expiry", running(3), (Running, 3, 5, None), None, 0),
                ("a takeover", running(3), granted(4), None, 0),
                (
                    "a takeover, the count left",
                    running(3),
                    granted(3),
                    miss,
                    0,
                ),
                ("at the bound", running(8), granted(9), None, 1),
                (
                    "at the bound, the count left",
                    running(8),
                    granted(8),
                    miss,
                    0,
                ),
                ("at the bound, two added", running(8), granted(10), miss, 1),
                (
                    "under the bound, the count left",
                    running(7),
                    granted(7),
                    miss,
                    0,
                ),
                (
                    "at the largest count",
                    running(u32::MAX),
                    granted(u32::MAX),
                    None,
                    0,
                ),
            ];
            for (leg, ahead, behind, clause, premises) in table {
                let tally = rests(&view(0, 1, ahead), &view(RESTED, 2, behind));
                let key = |clause| (clause, Concern::Key(Key::Task(task())));
                let end: Vec<_> = clause.into_iter().map(key).collect();
                assert_eq!(concerns(&tally), end, "{leg}");
                assert_eq!(tally.premises["rests"], premises, "{leg}");
            }
        }

        const NOBODY: u128 = 0;
        type TermRow = (tod_core::records::TaskState, u128, u32, u64, Option<u64>);

        fn term_view(at: u64, rows: impl IntoIterator<Item = (TaskId, TermRow)>) -> Snapshot {
            use tod_core::records::{Timestamp, WorkerId};
            let row = |(id, (state, holder, count, token, expiry)): (_, TermRow)| {
                let mut row = Task::new(id, Serves::Goal, scope(), home(), START);
                (row.state, row.grants_since_step) = (state, count);
                row.lease_holder = WorkerId::mint(START, holder).filter(|_| holder != NOBODY);
                row.fencing_token = FencingToken::new(token).expect("a token");
                row.lease_expires_at = expiry.map(Timestamp::from_millis);
                Versioned::new(Record::Task(row), token)
            };
            let rows = rows.into_iter().map(row);
            Snapshot::new(Timestamp::from_millis(at), rows, Vec::new(), Vec::new())
        }

        fn terms(
            [earlier, later]: [u64; 2],
            from: Option<TermRow>,
            to: TermRow,
        ) -> Vec<&'static str> {
            let before = term_view(earlier, from.map(|row| (task(), row)));
            let after = term_view(later, [(task(), to)]);
            term_clauses(&super::super::rests(&before, &after))
        }

        fn term_clauses(tally: &Tally) -> Vec<&'static str> {
            let key = Concern::Key(Key::Task(task()));
            let named = |(clause, concern)| {
                assert_eq!(concern, key, "{clause}");
                clause
            };
            concerns(tally).into_iter().map(named).collect()
        }

        #[test]
        fn rests_fails_a_grant_whose_lease_ends_ahead_of_its_floor() {
            use tod_core::records::TaskState::{Cancelled, Pending, Running, Waiting};
            const RESTED: u64 = 330_001;
            const MAX: u64 = u64::MAX;
            const NONE: [&str; 0] = [];
            const SHORT: [&str; 1] = ["grant.short"];
            let grant_from = |state, at, [held, holder]: [u128; 2], count, earlier, expiry| {
                let from = (state, held, count, 4, earlier);
                let to = (Running, holder, count + 1, 5, Some(expiry));
                terms([0, at], Some(from), to)
            };
            let floors = [
                ("its holder's", [1, 1], 1, 30_000),
                ("its holder's under the bound", [1, 1], 7, 30_000),
                ("another's", [1, 2], 1, 60_001),
                ("a holder's behind none", [NOBODY, 2], 1, 60_001),
                ("no holder's behind one", [1, NOBODY], 1, 60_001),
                ("no holder's behind none", [NOBODY; 2], 1, 30_000),
                ("its holder's at the bound", [1, 1], 8, 360_001),
                ("another's at the bound", [1, 2], 8, 360_001),
                (
                    "no holder's behind none at the bound",
                    [NOBODY; 2],
                    8,
                    360_001,
                ),
                ("its holder's above the bound", [1, 1], 9, 360_001),
                ("another's above the bound", [1, 2], 9, 360_001),
            ];
            for state in [Running, Pending, Waiting] {
                for (leg, holders, count, floor) in floors {
                    let judged =
                        |expiry| grant_from(state, RESTED, holders, count, Some(30_000), expiry);
                    assert_eq!(judged(floor), NONE, "{state:?}, {leg}");
                    assert_eq!(judged(floor - 1), SHORT, "{state:?}, {leg}, 1 ms less");
                }
            }
            let grant = |at, holder, count, earlier, expiry| {
                grant_from(Running, at, [1, holder], count, earlier, expiry)
            };
            let early = grant(RESTED - 1, 1, 8, Some(30_000), 360_000);
            assert_eq!(early, ["rest.early"], "a short grant inside the rest");
            assert_eq!(grant(RESTED, 2, 1, None, 1), NONE, "no earlier expiry");
            let last = |count, before| grant(MAX, 2, count, Some(MAX - before), MAX);
            assert_eq!(last(1, 30_001), NONE, "a floor at the largest time");
            assert_eq!(last(1, 30_000), SHORT, "a floor past it");
            assert_eq!(last(8, 330_000), SHORT, "a floor past it at the bound");

            let held = Some((Running, 1, 8, 4, Some(30_000)));
            let changes = [
                ("a renewal", (Running, 1, 8, 4, Some(1)), &[][..]),
                ("a cancel", (Cancelled, 1, 8, 5, Some(1)), &[]),
                ("a grant with no expiry", (Running, 2, 9, 5, None), &[]),
                (
                    "a grant that leaves the count",
                    (Running, 2, 8, 5, Some(1)),
                    &["rest.count", "grant.short"],
                ),
                (
                    "a grant that leaves the count, 1 ms under the floor at the bound",
                    (Running, 2, 8, 5, Some(360_000)),
                    &["rest.count", "grant.short"],
                ),
                (
                    "a grant that leaves the count, 1 ms past one term",
                    (Running, 2, 8, 5, Some(360_002)),
                    &["rest.count", "lease.long"],
                ),
            ];
            for (leg, to, end) in changes {
                assert_eq!(terms([0, RESTED], held, to), end, "{leg}");
            }
        }

        #[test]
        fn rests_fails_each_running_row_whose_lease_ends_past_one_term_from_the_later_time() {
            use tod_core::records::TaskState::{Cancelled, Done, Pending, Running, Waiting};
            const NONE: [&str; 0] = [];
            let held = |count, token, expiry| (Running, 1, count, token, Some(expiry));
            let first = Some(held(1, 4, 30_000));
            for (expiry, end) in [(130_000, &[][..]), (130_001, &["lease.long"])] {
                let table = [
                    ("a grant", first, held(2, 5, expiry)),
                    ("a renewal", first, held(1, 4, expiry)),
                    (
                        "an unmoved row",
                        Some(held(1, 4, expiry)),
                        held(1, 4, expiry),
                    ),
                    ("a new row", None, held(1, 4, expiry)),
                ];
                for (leg, from, to) in table {
                    assert_eq!(terms([99_999, 100_000], from, to), end, "{leg}: {expiry}");
                }
            }
            let alone = |at, row| terms([at; 2], Some(row), row);
            for state in [Pending, Waiting, Done, Cancelled] {
                let row = (state, 1, 1, 4, Some(u64::MAX));
                assert_eq!(alone(100_000, row), NONE, "{state:?}");
            }
            assert_eq!(alone(100_000, (Running, 1, 1, 4, None)), NONE, "no expiry");
            let last = alone(u64::MAX - 1, held(1, 4, u64::MAX));
            assert_eq!(
                last, NONE,
                "one term from a time ends past the largest time"
            );
        }

        #[test]
        fn lease_floor_fails_each_written_end_ahead_of_one_term_from_the_start_mark() {
            use tod_core::records::TaskState::{Cancelled, Pending, Running};
            const NONE: &[&str] = &[];
            const FLOOR: &[&str] = &["lease.floor"];
            let judge = |opened, from: Option<TermRow>, to| {
                let opened = tod_core::records::Timestamp::from_millis(opened);
                let before = term_view(0, from.map(|row| (task(), row)));
                let after = term_view(0, [(task(), to)]);
                let tally = super::super::lease_floor(&before, &after, opened);
                assert!(tally.premises.is_empty(), "{:?}", tally.premises);
                term_clauses(&tally)
            };
            let held = |count, expiry| (Running, 1, count, 4, expiry);
            let first = (Pending, NOBODY, 0, 4, None);
            let written = [
                ("a first grant", first, (1, 1, 5)),
                ("the same holder's", held(1, Some(500)), (1, 2, 5)),
                ("another holder's", held(1, Some(500)), (2, 2, 5)),
                ("at the bound", held(8, Some(500)), (1, 9, 5)),
                ("a holder and no expiry", held(1, None), (1, 2, 5)),
                ("a renewal", held(1, Some(500)), (1, 1, 4)),
                ("a shortening renewal", held(1, Some(40_000)), (1, 1, 4)),
            ];
            for (leg, from, (holder, count, token)) in written {
                let ends = |expiry| (Running, holder, count, token, Some(expiry));
                assert_eq!(judge(1_000, Some(from), ends(31_000)), NONE, "{leg}");
                assert_eq!(judge(1_000, Some(from), ends(30_999)), FLOOR, "{leg}");
            }
            let short = Some(30_999);
            for count in [1, 8] {
                let to = (Running, 1, count + 1, 5, short);
                let kept = judge(1_000, Some(held(count, short)), to);
                assert_eq!(kept, FLOOR, "an expiry left as it stood, from {count}");
            }

            let low = Some(1);
            let unread = [
                ("an unmoved row", Some(held(1, low)), held(1, low)),
                ("a cancel", Some(held(1, low)), (Cancelled, 1, 1, 5, low)),
                ("no expiry", Some(held(1, low)), (Running, 1, 2, 5, None)),
                ("an expiry set on none", Some(held(1, None)), held(1, low)),
                ("no earlier row", None, (Running, 1, 1, 5, low)),
            ];
            for (leg, from, to) in unread {
                assert_eq!(judge(1_000, from, to), NONE, "{leg}");
            }
            let last = |opened| judge(opened, Some(first), (Running, 1, 1, 5, Some(u64::MAX)));
            assert_eq!(last(u64::MAX - 30_000), NONE, "a floor at the largest time");
            assert_eq!(last(u64::MAX - 29_999), FLOOR, "a floor 1 ms past it");
        }

        #[test]
        fn lease_floor_judges_each_task_behind_one_that_it_leaves_alone() {
            use tod_core::records::{TaskState::Running, Timestamp};
            let ids = [1, 2, 3].map(|nth| TaskId::mint(START, nth).expect("an id"));
            assert!(ids.is_sorted());
            let [new, renewed, granted] = ids;
            let row = |id, token, expiry| (id, (Running, 1, 1, token, Some(expiry)));
            let before = term_view(0, [renewed, granted].map(|id| row(id, 4, 500)));
            let after = [(new, 5, 1), (renewed, 4, 30_999), (granted, 5, 30_999)];
            let after = term_view(0, after.map(|(id, token, expiry)| row(id, token, expiry)));
            let tally = super::super::lease_floor(&before, &after, Timestamp::from_millis(1_000));
            let short = |id| ("lease.floor", Concern::Key(Key::Task(id)));
            assert_eq!(concerns(&tally), [renewed, granted].map(short));
        }

        #[test]
        fn timeouts_fails_a_pass_s_timeout_beside_an_answer_pushed_ahead_of_it_and_unread() {
            use tod_core::records::Timestamp;
            use tod_core::records::WaitState::{Cancelled, Completed, Open, TimedOut};
            let (own, other) = (correlation(), CorrelationId::mint(START, 2));
            let judge = |due, in_pass, states: [_; 2], pushed: Option<_>, stored, late| {
                let at = |ms: i64| Timestamp::as_millis(due).checked_add_signed(ms);
                let at = |ms| Timestamp::from_millis(at(ms).expect("a time"));
                let [before, after] = states.map(|[first, judged]: [_; 2]| {
                    [(other.expect("an id"), first), (own, judged)].map(|(id, state)| {
                        let mut wait = wait(state);
                        (wait.correlation_id, wait.deadline) = (id, due);
                        Versioned::new(Record::Wait(wait), 1 + u64::from(state != Open))
                    })
                });
                let events = [(1, CorrelationId::mint(START, 9)), (4, stored)].map(|(n, names)| {
                    let mut event = event(n, &format!("a{n}"));
                    event.correlation_id = names;
                    Versioned::new(Record::Event(event), 1)
                });
                let view = |at, rows: [&[_]; 2]| Snapshot::new(at, rows.concat(), [], []);
                let after = view(at(late), [&after, &events]);
                let answered = |id| if id == own { pushed } else { Some(-1) }.map(at);
                let [stored_now, stored_before] = [&[], &events[..]].map(|held| {
                    let before = view(START, [&before, held]);
                    let tally = super::super::timeouts(in_pass, &before, &after, answered);
                    (concerns(&tally), tally.premises.get("timeouts").copied())
                });
                assert_eq!(stored_now, stored_before, "events of an earlier commit");
                stored_now
            };
            let red = vec![("timeout.unread", Concern::Key(Key::Wait(own)))];
            let rows = [
                ("unread", true, Some(-1), None, 29_999, &red[..]),
                ("another's is", true, Some(-1), other, 29_999, &red),
                ("at the deadline", true, Some(0), None, 29_999, &[]),
                ("behind the deadline", true, Some(1), None, 29_999, &[]),
                ("stored", true, Some(-1), Some(own), 29_999, &[]),
                ("the term's end", true, Some(-1), None, 30_000, &[]),
                ("behind the term", true, Some(-1), None, 30_001, &[]),
                ("no answer", true, None, None, 29_999, &[]),
                ("a role's own", false, Some(-1), None, 29_999, &[]),
            ];
            let states = |own| [[Open; 2], [Open, own]];
            for (leg, in_pass, pushed, stored, late, end) in rows {
                let (found, count) = judge(START, in_pass, states(TimedOut), pushed, stored, late);
                assert_eq!(found, end, "{leg}");
                assert_eq!(count, in_pass.then_some(1), "{leg}");
            }
            for later in [Open, Completed, Cancelled] {
                let left = judge(START, true, states(later), Some(-1), None, 29_999);
                assert_eq!(left, (vec![], Some(0)), "a wait that ends {later:?}");
            }
            let settled = judge(START, true, [[Open, TimedOut]; 2], Some(-1), None, 29_999);
            assert_eq!(settled, (vec![], Some(0)), "a wait settled ahead");
            let both = [[Open; 2], [TimedOut; 2]];
            let both = |stored| judge(START, true, both, Some(-1), stored, 29_999);
            assert_eq!(both(other), (red.clone(), Some(2)), "the second of two");
            let (found, count) = both(None);
            assert_eq!((found.len(), count), (2, Some(2)), "both of two");
            let first = other.map(|id| ("timeout.unread", Concern::Key(Key::Wait(id))));
            assert!(found.contains(&red[0]) && found.contains(&first.expect("an id")));
            let due = Timestamp::from_millis(u64::MAX - 1);
            for (late, end) in [(0, &red[..]), (1, &[])] {
                let left = judge(due, true, states(TimedOut), Some(-1), None, late);
                assert_eq!(left, (end.to_vec(), Some(1)), "{late} ms past {due:?}");
            }
        }

        #[test]
        fn pass_fence_judges_the_held_row_s_whole_change_from_its_earlier_state() {
            use tod_core::records::TaskState::{Running, Waiting};

            use super::super::pass_fence;
            let lease = (task(), FencingToken::INITIAL);
            let mut plain = Task::new(task(), Serves::Goal, scope(), home(), START);
            plain.state = Running;
            let later = |edit: fn(&mut Task)| {
                let mut row = plain.clone();
                edit(&mut row);
                row
            };
            let theirs = |edit: fn(&mut Task)| {
                let mut row = later(edit);
                row.id = TaskId::mint(START, 30).expect("a time inside the id range");
                vec![Record::Task(plain.clone()), Record::Task(row)]
            };
            let at = |held: &Task| vec![Record::Task(held.clone())];
            let open = |held: &Task| [at(held), vec![Record::Wait(wait(WaitState::Open))]].concat();
            let judge = |from: Vec<Record>, to: Vec<Record>| {
                let tally = pass_fence(Some(lease), &[], &snapshot(from), &snapshot(to));
                (concerns(&tally), tally.premise_count("pass_fence"))
            };
            let owed = (vec![("fence.owed", Concern::Key(Key::Task(task())))], 1);
            let passes = (vec![], 1);

            let woken = later(|row| row.woken = true);
            assert_eq!(judge(at(&plain), at(&woken)), passes, "a wake");
            assert_eq!(judge(at(&woken), at(&plain)), owed, "a wake cleared");
            let wide = later(|row| (row.woken, row.lease_expires_at) = (true, Some(START)));
            assert_eq!(judge(at(&plain), at(&wide)), owed, "a wake and an expiry");
            let both = later(|row| (row.woken, row.read_private) = (true, true));
            assert_eq!(judge(at(&plain), at(&both)), owed, "a wake and a fact");
            let parked = later(|row| row.state = Waiting);
            assert_eq!(judge(at(&plain), at(&parked)), owed, "a park");
            let expiry: fn(&mut Task) = |row| row.lease_expires_at = Some(START);
            let beside = judge(open(&plain), open(&later(expiry)));
            assert_eq!(beside, owed, "an expiry beside an open wait");
            let elsewhere = judge(theirs(|_| ()), theirs(expiry));
            assert_eq!(elsewhere, passes, "another task's row");
        }

        #[test]
        fn finished_fails_a_finishing_commit_whose_window_never_passed() {
            use super::super::finished;
            use crate::ports::Window;
            let verb = Verb::CommitStep {
                then: super::StepEnd::Finish,
                handled: Vec::new(),
                waits: Vec::new(),
                destinations: Vec::new(),
            };
            let lease = Some(Lease::new(task(), FencingToken::INITIAL, START));
            let mark = Mark {
                slot: SlotId(0),
                verb,
                lease,
            };
            let (mut passed, mut refused) = (Window::default(), Window::default());
            (passed.passed, passed.refused, refused.refused) = (true, true, true);
            let unproven = ("admitted.finish", Concern::Key(Key::Task(task())));
            let windows = [
                (
                    Some(Window {
                        passed: true,
                        refused: false,
                    }),
                    vec![],
                ),
                (Some(passed), vec![]),
                (Some(refused), vec![unproven.clone()]),
                (Some(Window::default()), vec![unproven]),
                (None, vec![]),
            ];
            for (window, failed) in windows {
                let tally = finished(&mark, window);
                assert_eq!((concerns(&tally), tally.premises["finished"]), (failed, 1));
            }
        }

        #[test]
        fn found_reports_a_sent_request_a_stored_wait_and_a_settled_operation_under_the_held_lease()
        {
            use tod_core::records::OperationState::{
                Confirmed, Dispatched, Failed, Intended, Unknown,
            };
            use tod_core::records::{OperationState, WorkerId};

            use super::super::found;
            use crate::ports::Found::{Denied, Sent, Settled, Stored};
            type Scopes = fn(&mut Vec<Scope>);
            type Edit = fn(&mut Task);
            fn view(state: OperationState, scopes: Scopes, edit: Edit) -> Snapshot {
                let token = FencingToken::INITIAL.successor();
                let base = admitting(scopes);
                let rows = base
                    .records()
                    .values()
                    .map(|held| match held.record().clone() {
                        Record::Task(mut held) => {
                            held.lease_holder = WorkerId::mint(START, 40);
                            held.lease_expires_at = Some(START);
                            held.fencing_token = token.expect("a token above the initial one");
                            edit(&mut held);
                            Record::Task(held)
                        }
                        Record::Operation(mut held) => {
                            held.state = state;
                            Record::Operation(held)
                        }
                        other => other,
                    });
                snapshot(rows.collect())
            }
            fn paused(mut scope: Scope) -> Scope {
                scope.paused_at = Some(START);
                scope
            }
            let rows = |at: Snapshot| -> Vec<Record> {
                at.records()
                    .values()
                    .map(Versioned::record)
                    .cloned()
                    .collect()
            };
            let plain = |state| view(state, |_| (), |_| ());
            let stored =
                |wait| snapshot([rows(plain(Intended)), vec![Record::Wait(wait)]].concat());
            let moved = |edit: fn(&mut Operation)| {
                let held = rows(plain(Confirmed)).into_iter().map(|row| match row {
                    Record::Operation(mut held) => {
                        edit(&mut held);
                        Record::Operation(held)
                    }
                    other => other,
                });
                snapshot(held.collect())
            };
            let theirs_op: fn(&mut Operation) =
                |held| held.task = TaskId::mint(START, 41).expect("a time inside the id range");
            let elsewhere_op: fn(&mut Operation) =
                |held| held.compartment = CompartmentId::of(root());
            let unheld: Edit = |held| (held.lease_holder, held.lease_expires_at) = (None, None);
            let exposed: Edit = |held| held.exposed = true;
            let private: Edit = |held| held.read_private = true;
            let bare: Scopes = |scopes| scopes[0].authority = Authority::empty();
            let mut theirs = wait(WaitState::Open);
            theirs.task = TaskId::mint(START, 41).expect("a time inside the id range");
            let send = Verb::RequestEffect(to(0));
            let elsewhere = Verb::RequestEffect(to(1));
            let register = Verb::RegisterWait(correlation());
            let dispatch = Verb::Dispatch(operation().id);
            let mut cases = vec![
                (plain(Intended), &send, None),
                (plain(Confirmed), &elsewhere, None),
                (moved(theirs_op), &send, None),
                (plain(Intended), &register, None),
                (stored(theirs), &register, None),
                (plain(Intended), &dispatch, None),
                (plain(Dispatched), &dispatch, None),
                (moved(theirs_op), &dispatch, None),
                (moved(elsewhere_op), &dispatch, None),
                (lacking(&Key::Task(task())), &dispatch, None),
                (view(Confirmed, |_| (), unheld), &dispatch, None),
                (view(Intended, |_| (), exposed), &dispatch, None),
                (view(Intended, |_| (), private), &dispatch, None),
            ];
            for state in [Dispatched, Confirmed, Failed, Unknown] {
                cases.push((plain(state), &send, Some(Sent)));
            }
            for state in [
                WaitState::Open,
                WaitState::Completed,
                WaitState::TimedOut,
                WaitState::Cancelled,
            ] {
                cases.push((stored(wait(state)), &register, Some(Stored(state))));
            }
            for state in [Confirmed, Failed, Unknown] {
                cases.push((plain(state), &dispatch, Some(Settled(state))));
                cases.push((view(state, bare, |_| ()), &dispatch, Some(Settled(state))));
            }
            let token = FencingToken::INITIAL.successor().expect("a token");
            for (at, (held, verb, answer)) in cases.iter().enumerate() {
                let got = found(held, task(), token, verb);
                assert_eq!(got, *answer, "case {at}, {verb:?}");
            }
            fn ungranted() -> Authority {
                Authority::empty().with_publish(to(1))
            }
            let grounds: [(&str, Scopes); 6] = [
                ("a paused store", |scopes| {
                    scopes.push(paused(Scope::store(START)))
                }),
                ("an unresolved chain", |scopes| scopes.truncate(1)),
                ("a paused scope", |scopes| {
                    scopes[0] = paused(scopes[0].clone())
                }),
                ("a paused root", |scopes| {
                    scopes[1] = paused(scopes[1].clone())
                }),
                ("a scope with no grant", |scopes| {
                    scopes[0].authority = ungranted()
                }),
                ("a root with no grant", |scopes| {
                    scopes[1].authority = ungranted()
                }),
            ];
            let (none, both): (Edit, Edit) = (
                |_| (),
                |held| (held.exposed, held.read_private) = (true, true),
            );
            let mut grounds: Vec<(&str, Scopes, Edit)> = grounds
                .map(|(ground, scopes)| (ground, scopes, none))
                .to_vec();
            grounds.push(("an exposed and private task", |_| (), both));
            for (ground, scopes, edit) in grounds {
                for state in [Intended, Dispatched] {
                    let got = found(&view(state, scopes, edit), task(), token, &dispatch);
                    assert_eq!(got, Some(Denied), "{ground}, {state:?}");
                }
            }
            let later = token.successor().expect("a later token");
            let got = found(&plain(Confirmed), task(), later, &dispatch);
            assert_eq!(got, None, "another token");
            let unbounded: Edit = |held| held.lease_expires_at = None;
            let got = found(
                &view(Confirmed, |_| (), unbounded),
                task(),
                token,
                &dispatch,
            );
            assert_eq!(got, None, "a lease holder with no expiry");
            let last = FencingToken::new(u64::MAX).expect("a token");
            let first: Edit = |held| held.fencing_token = FencingToken::INITIAL;
            let top: Edit =
                |held| held.fencing_token = FencingToken::new(u64::MAX).expect("a token");
            for (edit, reserved) in [(first, FencingToken::INITIAL), (top, last)] {
                let got = found(&view(Confirmed, |_| (), edit), task(), reserved, &dispatch);
                assert_eq!(got, None, "the reserved token {reserved:?}");
            }
        }
    }
}
