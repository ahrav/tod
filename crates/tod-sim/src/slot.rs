//! The slot context: one simulated worker's kernel handle over its wrapped ports, and the marks around each verb.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::predicates::{Concern, Snapshot, Tally, Violation};
use tod_core::records::{EventStatus, Key, SourceId, Timestamp, WaitState, WorkerId};
use tod_core::verbs::{IntakeHealth, Lease};
use tod_kernel::{Kernel, KernelError};

use crate::ports::{Engine, Probe, SlotId, Verb};
use crate::report::{Counts, Word};
use crate::seed::below;
use crate::world::{Filled, World};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// An attempt's key in the memory: an action name, which carries its role, and two plan ordinals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Attempt(pub &'static str, pub usize, pub usize);

#[derive(Clone)]
pub struct Shared {
    pub world: Arc<World>,
    pub engine: Arc<dyn Engine>,
    pub applied: Arc<AtomicU64>,
    pub words: BTreeSet<Word>,
    pub decide: Arc<dyn Fn(SlotId, u16, u64) + Send + Sync>,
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
            changed: BTreeSet::new(),
            counters: Counts::new(),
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

    /// Marks the start of `verb` with `lease`, hands the kernel to `run` and marks the verb's end. The engine
    /// records the verb and the lease at the start mark; the context keeps no copy of either. `run` makes the
    /// one kernel call that `verb` names, under `lease` where the verb is fenced; a panic inside `run` unwinds
    /// past the end mark to the engine.
    ///
    /// # Panics
    ///
    /// On `Verb::IntakeHealth`, whose form is `probe`, and where `lease` is present for a verb that is not
    /// fenced (`CommitStep`, `RegisterWait`, `RequestEffect`, `Dispatch`) or absent for one that is.
    pub fn call<T>(
        &mut self,
        verb: Verb,
        lease: Option<&Lease>,
        run: impl FnOnce(&Kernel) -> Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        use Verb as V;
        let fenced = match verb {
            V::IntakeHealth(_) => panic!("intake_health goes through probe"),
            V::CommitStep { .. } | V::RegisterWait(_) => true,
            V::Dispatch(_) | V::RequestEffect(_) => true,
            _ => false,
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

    /// `true` where the memory holds `attempt` with the current stamp, so a move of any part of the stamp, by
    /// any slot, releases the attempt.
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

/// I1.f requires each event named in `handled` to exist in `after` with status `Handled` and a task matching
/// the mark's optional lease task. I6.g requires each named wait to be stored under its key and each named
/// destination to hold an operation of the lease's task; a mark with no lease judges no destination. `after` is
/// the snapshot after the first commit that the marked slot's own port call applies inside the verb. Only
/// `CommitStep` marks count toward the premise.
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
    let task = mark.lease.as_ref().map(|lease| lease.task);
    judged(&mut tally, NAME);
    for &id in handled {
        let event = after.event(id).filter(|event| event.task.is_some());
        if !event.is_some_and(|event| event.status == EventStatus::Handled && event.task == task) {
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

/// I3.b for a `register_wait` mark with a lease: where `start` holds no wait under the mark's correlation id and
/// holds a `Pending` completion of it, unbound or bound to the lease's task, the wait that `after` holds under
/// that id is not `Open`. Each such call counts one premise. `start` is the last snapshot before the slot's start
/// mark and `after` the snapshot after the call's own commit; the engine picks that commit, the one whose puts
/// hold the wait's key.
pub fn registration(mark: &Mark, start: &Snapshot, after: &Snapshot) -> Tally {
    const NAME: &str = "registration";
    let mut tally = rule(NAME);
    let (&Verb::RegisterWait(correlation), Some(lease)) = (&mark.verb, &mark.lease) else {
        return tally;
    };
    let Some(wait) = after.wait(correlation) else {
        return tally;
    };
    let completion = start.events().any(|event| {
        event.correlation_id == Some(correlation)
            && event.status == EventStatus::Pending
            && event.task.is_none_or(|task| task == lease.task)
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

    fn task_id() -> tod_core::records::TaskId {
        tod_core::records::TaskId::mint(START, 2).expect("a time inside the id range")
    }

    #[test]
    #[should_panic(expected = "a lease marks a fenced verb")]
    fn call_refuses_a_fenced_verb_with_no_lease() {
        let rig = rig();
        let mut slot = rig.slot(A, 0);
        let verb =
            Verb::RegisterWait(tod_core::records::CorrelationId::mint(START, 3).expect("an id"));
        let _ = slot.call(verb, None, |_| Ok(()));
    }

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
            CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey,
            EventId, EventKind, EventStatus, FencingToken, Key, Operation, OperationId, ScopeId,
            Serves, SourceId, TaskId, Trigger, Wait, WaitState,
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

        fn step_mark(handled: &[EventId]) -> Mark {
            let verb = Verb::CommitStep {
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
            let mut unbound = first.clone();
            unbound.task = None;
            let lone = Mark {
                verb: Verb::CommitStep {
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
                ..mark
            };
            let unjudged = commit_step(&other, &snapshot(Vec::new()));
            assert!(unjudged.is_clean());
            assert_eq!(unjudged.premise_count("commit_step"), 0);
        }

        fn wait_mark() -> Mark {
            let lease = Lease::new(task(), FencingToken::INITIAL, START);
            Mark {
                slot: SlotId(0),
                verb: Verb::RegisterWait(correlation()),
                lease: Some(lease),
            }
        }

        #[test]
        fn registration_rejects_an_open_wait_beside_its_pending_completion() {
            let mark = wait_mark();
            let mut completion = event(5, "c1");
            completion.task = None;
            completion.correlation_id = Some(correlation());
            let start = snapshot(vec![Record::Event(completion.clone())]);
            let mut handled = completion.clone();
            handled.status = EventStatus::Handled;
            handled.task = Some(task());
            let after = |state| {
                snapshot(vec![
                    Record::Event(handled.clone()),
                    Record::Wait(wait(state)),
                ])
            };
            let passing = registration(&mark, &start, &after(WaitState::Completed));
            assert!(passing.is_clean());
            assert_eq!(passing.premise_count("registration"), 1);
            let i3_b = [("I3.b", Concern::Key(Key::Wait(correlation())))];
            let failing = registration(&mark, &start, &after(WaitState::Open));
            assert_eq!(concerns(&failing), i3_b);
            assert_eq!(failing.premise_count("registration"), 1);
            let mut bound = completion.clone();
            bound.task = Some(task());
            for early in [completion.clone(), bound] {
                let start = snapshot(vec![Record::Event(early.clone())]);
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
                let late = registration(&mark, &snapshot(Vec::new()), &missed);
                assert_eq!(late.premise_count("registration"), 0, "a late arrival");
            }
            let mut ours = completion.clone();
            ours.task = Some(task());
            let early = snapshot(vec![Record::Event(ours.clone())]);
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
            let unjudged = |start: Vec<Record>| {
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
