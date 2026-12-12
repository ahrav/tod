//! The slot context: one simulated worker's kernel handle over its wrapped ports, and the marks around each verb.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::predicates::{Concern, Snapshot, Tally, Violation};
use tod_core::records::{
    CorrelationId, EventStatus, Key, SourceId, Timestamp, WaitState, WorkerId,
};
use tod_core::verbs::{IntakeHealth, Lease};
use tod_kernel::{Kernel, KernelError};

use crate::ports::{Engine, Probe, SlotId, Verb};
use crate::report::{Counts, Word};
use crate::seed::below;
use crate::world::{Filled, World};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Phase {
    Fault,
    Liveness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    commits: u64,
    at: Timestamp,
    pushes: usize,
    phase: Phase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Attempt {
    pub action: &'static str,
    pub ordinals: (usize, usize),
}

impl Attempt {
    pub const fn new(action: &'static str, first: usize, second: usize) -> Self {
        Self {
            action,
            ordinals: (first, second),
        }
    }
}

#[derive(Clone)]
pub struct Shared {
    pub world: Arc<World>,
    pub engine: Arc<dyn Engine>,
    pub applied: Arc<AtomicU64>,
    pub words: BTreeSet<Word>,
}

pub struct SlotContext {
    slot: SlotId,
    shared: Shared,
    filled: Filled,
    stream: InMemoryEntropy,
    phase: Phase,
    changed: BTreeSet<Word>,
    counters: Counts,
    memory: BTreeMap<Attempt, Stamp>,
    lease: Option<Lease>,
}

impl SlotContext {
    pub fn new(slot: SlotId, shared: Shared, stream: InMemoryEntropy, offset: i64) -> Self {
        let filled = shared.world.fill(slot, offset, Arc::clone(&shared.engine));
        Self {
            slot,
            shared,
            filled,
            stream,
            phase: Phase::Fault,
            changed: BTreeSet::new(),
            counters: Counts::new(),
            memory: BTreeMap::new(),
            lease: None,
        }
    }

    /// A fresh worker takes the slot: it keeps the slot's stream, counters and reported words, and starts with
    /// no lease value and an empty memory, since a fresh worker knows only what the store holds.
    pub fn refill(&mut self, offset: i64) {
        let engine = Arc::clone(&self.shared.engine);
        self.filled = self.shared.world.fill(self.slot, offset, engine);
        self.memory.clear();
        self.lease = None;
    }

    pub const fn slot(&self) -> SlotId {
        self.slot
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

    /// Marks the start of `verb` with `lease`, hands the kernel to `run` and marks the verb's end. The engine
    /// records the verb and the lease at the start mark; the context keeps no copy of either.
    pub fn call<T>(
        &mut self,
        verb: Verb,
        lease: Option<&Lease>,
        run: impl FnOnce(&Kernel) -> Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        let probe = matches!(verb, Verb::IntakeHealth(_));
        assert!(!probe, "intake_health goes through SlotContext::probe");
        let engine = Arc::clone(&self.shared.engine);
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
        let engine = Arc::clone(&self.shared.engine);
        engine.start(self.slot, &verb, None);
        let before = (self.applied(), self.shared.world.store_time());
        let result = self.filled.kernel.intake_health(source);
        let judged = before == (self.applied(), self.shared.world.store_time());
        let probe = result.as_ref().ok().map(|answer| Probe {
            answer: answer.clone(),
            judged,
        });
        engine.end(self.slot, &verb, probe.as_ref());
        result.map(|answer| (answer, judged))
    }

    /// Draws below `bound` from the slot's workload stream.
    pub fn draw(&self, bound: u64) -> u64 {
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
        self.changed.insert(word);
    }

    pub fn take_changed(&mut self) -> BTreeSet<Word> {
        std::mem::take(&mut self.changed)
    }

    pub fn count(&mut self, name: &'static str) {
        let count = self.counters.entry(name).or_insert(0);
        *count = count.saturating_add(1);
    }

    pub const fn counters(&self) -> &Counts {
        &self.counters
    }

    pub fn applied(&self) -> u64 {
        self.shared.applied.load(Ordering::Relaxed)
    }

    /// The state an attempt sees: the run's applied commits, the store's time, the pushes and the phase.
    pub fn stamp(&self) -> Stamp {
        Stamp {
            commits: self.applied(),
            at: self.shared.world.store_time(),
            pushes: self.shared.world.pushed(),
            phase: self.phase,
        }
    }

    /// `true` where the memory holds `attempt` as having changed nothing on the current state.
    pub fn tried(&self, attempt: Attempt) -> bool {
        self.memory.get(&attempt) == Some(&self.stamp())
    }

    pub fn remember(&mut self, attempt: Attempt, stamp: Stamp) {
        self.memory.insert(attempt, stamp);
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
}

/// A verb's start mark as the engine records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub slot: SlotId,
    pub verb: Verb,
    pub lease: Option<Lease>,
}

fn rule(function: &'static str) -> Tally {
    let mut tally = Tally::default();
    tally.premises.insert(function, 0);
    tally
}

fn judged(tally: &mut Tally, function: &'static str) {
    let count = tally.premises.entry(function).or_insert(0);
    *count = count.saturating_add(1);
}

fn fail(tally: &mut Tally, function: &'static str, clause: &'static str, key: Key) {
    let violation = Violation::new(function, clause, Concern::Key(key));
    tally.violations.push(violation);
}

/// I1.f and I6.g over `after`, the snapshot after the first commit that the marked slot's own port call
/// applies inside a `commit_step`: each handled event is `Handled` (I1.f), each wait is stored, and each intent
/// is stored as an operation of the lease's task at its destination (I6.g). A mark of another verb or without a
/// lease is not judged.
pub fn commit_step(mark: &Mark, after: &Snapshot) -> Tally {
    const NAME: &str = "commit_step";
    let mut tally = rule(NAME);
    let Verb::CommitStep {
        handled,
        waits,
        destinations,
    } = &mark.verb
    else {
        return tally;
    };
    let Some(lease) = &mark.lease else {
        return tally;
    };
    judged(&mut tally, NAME);
    for &id in handled {
        if after.event(id).map(|event| event.status) != Some(EventStatus::Handled) {
            fail(&mut tally, NAME, "I1.f", Key::Event(id));
        }
    }
    for &id in waits {
        if after.wait(id).is_none() {
            fail(&mut tally, NAME, "I6.g", Key::Wait(id));
        }
    }
    for to in destinations {
        let mut ours = after.operations();
        if !ours.any(|held| held.task == lease.task && held.destination == *to) {
            fail(&mut tally, NAME, "I6.g", Key::Task(lease.task));
        }
    }
    tally
}

/// I3.b: a `register_wait` whose own commit adds the wait under `correlation`, where `start`, the last snapshot
/// before the slot's start mark, held a `Pending` completion of it, unbound or bound to the wait's task, does
/// not leave the wait `Open` in `after`, the snapshot after that commit.
pub fn registration(correlation: CorrelationId, start: &Snapshot, after: &Snapshot) -> Tally {
    const NAME: &str = "registration";
    let mut tally = rule(NAME);
    let Some(wait) = after.wait(correlation) else {
        return tally;
    };
    let completion = start.events().any(|event| {
        event.correlation_id == Some(correlation)
            && event.status == EventStatus::Pending
            && event.task.is_none_or(|task| task == wait.task)
    });
    if start.wait(correlation).is_some() || !completion {
        return tally;
    }
    judged(&mut tally, NAME);
    if wait.state == WaitState::Open {
        fail(&mut tally, NAME, "I3.b", Key::Wait(correlation));
    }
    tally
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tod_core::ports::entropy::{Entropy, InMemoryEntropy};
    use tod_core::records::Timestamp;
    use tod_core::verbs::{HealthState, Step, StepEnd};

    use super::{Mark, Shared, SlotContext};
    use crate::ports::scripted::Seen;
    use crate::ports::{Probe, Verb};
    use crate::roles::intake::Pump;
    use crate::world::World;
    use crate::world::testing::{A, B, START, arrival, rig, source};

    fn send<T: Send>() {}

    #[test]
    fn every_type_the_engine_owns_is_send() {
        send::<World>();
        send::<Shared>();
        send::<SlotContext>();
        send::<Mark>();
        send::<Pump>();
    }

    fn marks(seen: &[Seen]) -> Vec<Seen> {
        let mark = |entry: &&Seen| matches!(entry, Seen::Start(..) | Seen::End(..));
        seen.iter().filter(mark).cloned().collect()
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
    }

    #[test]
    fn a_probe_is_judged_where_no_commit_applied_and_the_store_time_held() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let (answer, judged) = slot.probe(&source(0)).expect("an answer");
        assert_eq!((answer.state, judged), (HealthState::Quiet, true));
        let verb = Verb::IntakeHealth(source(0));
        let end = Seen::End(A, verb.clone(), Some(Probe { answer, judged }));
        assert_eq!(marks(&rig.engine.seen()).last(), Some(&end));

        let calls = |seen: &[Seen]| {
            seen.iter()
                .filter(|entry| matches!(entry, Seen::Before(A, _)))
                .count()
        };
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
        slot.refill(0);
        assert_ne!(slot.worker(), first.0);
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
        use tod_core::predicates::{Snapshot, Tally};
        use tod_core::records::{
            CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey,
            EventId, EventKind, EventStatus, FencingToken, Operation, OperationId, ScopeId, Serves,
            SourceId, TaskId, Trigger, Wait, WaitState,
        };
        use tod_core::records::{EffectKind, Event};
        use tod_core::verbs::Lease;

        use super::super::{Mark, commit_step, registration};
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

        fn event(draw: u128, key: &str) -> Event {
            let id = EventId::mint(START, draw).expect("a time inside the id range");
            let source = SourceId::new("alpha").expect("a valid source");
            let delivery = DeliveryId::new(source, DeliveryKey::new(key).expect("a valid key"));
            let kind = EventKind::new("request").expect("a valid label");
            let compartment = CompartmentId::of(scope());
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
            let compartment = CompartmentId::of(scope());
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
            let compartment = CompartmentId::of(scope());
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

        fn clauses(tally: &Tally) -> Vec<&'static str> {
            tally
                .violations
                .iter()
                .map(|violation| violation.clause)
                .collect()
        }

        fn step_mark(handled: EventId) -> Mark {
            let verb = Verb::CommitStep {
                handled: vec![handled],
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

        #[test]
        fn commit_step_rejects_each_edit_by_exactly_its_clause() {
            let mut handled = event(4, "k1");
            handled.status = EventStatus::Handled;
            let mark = step_mark(handled.id);
            let whole = || {
                vec![
                    Record::Event(handled.clone()),
                    Record::Wait(wait(WaitState::Open)),
                    Record::Operation(operation()),
                ]
            };
            let passing = commit_step(&mark, &snapshot(whole()));
            assert!(passing.is_clean());
            assert_eq!(passing.premise_count("commit_step"), 1);
            let mut pending = whole();
            pending[0] = Record::Event(event(4, "k1"));
            assert_eq!(clauses(&commit_step(&mark, &snapshot(pending))), ["I1.f"]);
            let mut no_wait = whole();
            no_wait.remove(1);
            assert_eq!(clauses(&commit_step(&mark, &snapshot(no_wait))), ["I6.g"]);
            let mut no_intent = whole();
            no_intent.remove(2);
            assert_eq!(clauses(&commit_step(&mark, &snapshot(no_intent))), ["I6.g"]);
            let other = Mark {
                verb: Verb::Claim(task()),
                ..mark
            };
            let unjudged = commit_step(&other, &snapshot(Vec::new()));
            assert!(unjudged.is_clean());
            assert_eq!(unjudged.premise_count("commit_step"), 0);
        }

        #[test]
        fn registration_rejects_an_open_wait_beside_its_pending_completion() {
            let mut completion = event(5, "c1");
            completion.task = None;
            completion.correlation_id = Some(correlation());
            let start = snapshot(vec![Record::Event(completion.clone())]);
            let mut handled = completion.clone();
            handled.status = EventStatus::Handled;
            let completed = vec![
                Record::Event(handled),
                Record::Wait(wait(WaitState::Completed)),
            ];
            let passing = registration(correlation(), &start, &snapshot(completed));
            assert!(passing.is_clean());
            assert_eq!(passing.premise_count("registration"), 1);
            let open = vec![
                Record::Event(completion),
                Record::Wait(wait(WaitState::Open)),
            ];
            let failing = registration(correlation(), &start, &snapshot(open.clone()));
            assert_eq!(clauses(&failing), ["I3.b"]);
            let unjudged = registration(correlation(), &snapshot(Vec::new()), &snapshot(open));
            assert_eq!(unjudged.premise_count("registration"), 0);
        }
    }
}
