//! The gate's rules over the stored task row: `read` stores the two facts its served record owes, `dispatch`
//! holds the send of a task that holds both, `propose_change` refuses every target, a flagged claim is served
//! within its own scope, and a completion settles a wait of its own compartment alone.
//!
//! Each case seeds its choice stream with `TOD_SEED` and its label.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::records::{
    Authority, Budget, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId, Cost,
    DeliveryKey, DestinationId, EffectKind, EventId, EventKind, EventStatus, Key, LinkId, LinkKind,
    Note, NoteId, OperationId, OperationState, Origin, Receipt, RunId, Scope, ScopeId, Serves,
    SourceCursor, SourceId, Statement, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState,
    TraceId, WaitState, WorkerId,
};
use tod_core::verbs::{
    ChangeRequest, EffectRequest, LEASE_TERM_MS, Lease, Question, SettleOutcome, Settlement, Step,
    StepEnd, ToolRequest,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

use support::*;

const PUBLISH: KernelError = KernelError::Denied(DenialKind::Publish);
const READ: KernelError = KernelError::Denied(DenialKind::Read);
const OVERSIGHT: KernelError = KernelError::Denied(DenialKind::Oversight);

/// The rig with its kernel over the hooked store, the case's stream of choices, and a second compartment,
/// `far`'s, that the rig's root scope reads beside its own.
struct World {
    rig: Rig,
    store: Arc<Hooked>,
    stream: RefCell<Stream>,
    far: ScopeId,
}

impl World {
    fn new(label: &str) -> Self {
        let (rig, store) = Rig::over(Hooked::over);
        let far = ScopeId::mint(rig.at(), rig.draw()).unwrap();
        let world = Self {
            rig,
            store,
            stream: RefCell::new(Stream::new(tod_seed(), label)),
            far,
        };
        let reads = [world.home(), world.far()];
        world.put_scope(world.rig.scope, None, &reads, true);
        world
    }

    fn observer(&self) -> &InMemoryRecordStore {
        self.rig.observer()
    }

    fn kernel(&self) -> &Kernel {
        &self.rig.kernel
    }

    /// The handle the rig's kernel commits through.
    fn caller(&self) -> &InMemoryRecordStore {
        self.store.records()
    }

    fn draw(&self) -> u64 {
        self.stream.borrow_mut().draw()
    }

    fn home(&self) -> CompartmentId {
        CompartmentId::of(self.rig.scope)
    }

    fn far(&self) -> CompartmentId {
        CompartmentId::of(self.far)
    }

    fn scope_id(&self) -> ScopeId {
        ScopeId::mint(self.rig.at(), self.rig.draw()).unwrap()
    }

    /// The owner's commit of scope `id` under `parent`, reading `reads` and publishing to `tracker` where
    /// `publish` holds.
    fn put_scope(
        &self,
        id: ScopeId,
        parent: Option<ScopeId>,
        reads: &[CompartmentId],
        publish: bool,
    ) {
        let mut authority = Authority::empty();
        for &compartment in reads {
            authority = authority.with_read(compartment);
        }
        if publish {
            authority = authority.with_publish(tracker());
        }
        let budget = Budget::capped_at(Cost::from_billionths(1));
        let mut scope = Scope::new(id, authority, budget, CompartmentId::of(id), self.rig.at());
        scope.parent = parent;
        self.rig.put(Record::Scope(scope));
    }

    fn task_in(&self, scope: ScopeId, compartment: CompartmentId, facts: (bool, bool)) -> TaskId {
        let id = TaskId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let mut task = Task::new(id, Serves::Goal, scope, compartment, self.rig.at());
        (task.exposed, task.read_private) = facts;
        self.rig.put(Record::Task(task));
        id
    }

    fn clean_task(&self) -> TaskId {
        self.task_in(self.rig.scope, self.home(), (false, false))
    }

    fn facts(&self, task: TaskId) -> (bool, bool) {
        let (task, _) = self.rig.task(task);
        (task.exposed, task.read_private)
    }

    fn subject_in(&self, scope: ScopeId, compartment: CompartmentId) -> Key {
        let id = SubjectId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let kind = SubjectKind::new("test").unwrap();
        let subject = Subject::new(id, kind, scope, compartment, self.rig.at());
        self.rig.put(Record::Subject(subject));
        Key::Subject(id)
    }

    fn claim_in(
        &self,
        scope: ScopeId,
        compartment: CompartmentId,
        flag: bool,
        state: ClaimState,
    ) -> Key {
        let Key::Subject(subject) = self.subject_in(scope, compartment) else {
            unreachable!("a subject key")
        };
        self.twin_of(subject, scope, compartment, flag, state)
    }

    /// Claims for the same `subject` share a statement and evidence hash.
    fn twin_of(
        &self,
        subject: SubjectId,
        scope: ScopeId,
        compartment: CompartmentId,
        flag: bool,
        state: ClaimState,
    ) -> Key {
        let id = ClaimId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let statement = Statement::new(&format!("subject {subject:?} fails")).unwrap();
        let run = RunId::mint(self.rig.at(), 1).unwrap();
        let mut claim = tod_core::records::Claim::new(
            id,
            subject,
            statement,
            run,
            flag,
            scope,
            compartment,
            self.rig.at(),
        );
        claim.state = state;
        let hash = ContentHash::of(format!("{subject:?}").as_bytes());
        claim.evidence = vec![tod_core::records::EvidenceRef::Blob(hash)];
        self.rig.put(Record::Claim(claim));
        Key::Claim(id)
    }

    fn note_in(&self, scope: ScopeId, compartment: CompartmentId, sources: Vec<Key>) -> Key {
        let id = NoteId::mint(self.rig.at(), self.rig.draw()).unwrap();
        let body = ContentHash::of(b"a derived note");
        let mut note = Note::new(id, body, scope, compartment, self.rig.at());
        note.sources = sources;
        self.rig.put(Record::Note(note));
        Key::Note(id)
    }

    fn effect(&self, tag: &str, to: &DestinationId) -> EffectRequest {
        let payload = format!("{tag} {}", self.draw()).into_bytes();
        EffectRequest::new(EffectKind::new(tag).unwrap(), to.clone(), payload)
    }

    fn intend(
        &self,
        lease: &Lease,
        compartment: CompartmentId,
        effect: EffectRequest,
    ) -> OperationId {
        let (kind, to) = (&effect.kind, &effect.destination);
        let want = OperationId::derive(compartment, lease.task, Serves::Goal, kind, to);
        assert_eq!(self.kernel().request_effect(lease, effect), Ok(want));
        want
    }

    fn state(&self) -> (Vec<tod_core::ports::record_store::Versioned>, u64) {
        (snapshot(self.observer()), self.caller().commits())
    }
}

fn told<T: std::fmt::Debug>(answer: &Result<T, KernelError>) -> Result<String, KernelError> {
    answer
        .as_ref()
        .map(|value| format!("{value:?}"))
        .map_err(Clone::clone)
}

/// One verb's answer in `every_verb`, with the commits its call made through the rig kernel's handle.
struct Answer {
    verb: &'static str,
    answer: Result<String, KernelError>,
    commits: u64,
}

const READ_ONLY: [&str; 3] = ["intake_health", "next_work", "wake_context"];
const REFUSING: [(&str, KernelError); 3] = [
    ("propose_change", OVERSIGHT),
    ("run_tool", KernelError::NotBuilt),
    ("ask_person", KernelError::NotBuilt),
];

/// Runs every rig kernel verb under `task`, a `Pending` task in the rig's scope and home compartment, exercising
/// each success path where one exists. Returns answers in call order.
fn every_verb(world: &World, task: TaskId) -> Vec<Answer> {
    let (rig, kernel) = (&world.rig, world.kernel());
    let mut answers = Vec::new();
    let mut call = |verb: &'static str, answer: Result<String, KernelError>, before: u64| {
        let commits = world.caller().commits() - before;
        answers.push(Answer {
            verb,
            answer,
            commits,
        });
    };
    let at = || world.caller().commits();
    let before = at();
    let lease = kernel.claim(task);
    call("claim", told(&lease), before);
    let lease = lease.expect("the sweep's task is claimable");
    let before = at();
    let renewed = kernel.renew(&lease);
    call("renew", told(&renewed), before);
    let lease = renewed.unwrap_or(lease);
    let correlation = rig.correlation();
    let before = at();
    let wait = wait_on(correlation, rig.at().as_millis() + 50_000);
    call(
        "register_wait",
        told(&kernel.register_wait(&lease, wait)),
        before,
    );
    let key = |tag: &str| DeliveryKey::new(&format!("{tag}-{}", world.draw())).unwrap();
    let kind = EventKind::new("build").unwrap();
    let goal = Arrival::new(key("goal"), kind.clone(), vec![], b"goal".to_vec());
    let completion = Arrival::new(key("done"), kind, vec![], b"done".to_vec());
    rig.ports.intake().push(&rig.source, goal);
    rig.ports
        .intake()
        .push(&rig.source, completion.with_correlation_id(correlation));
    let before = at();
    let taken = kernel.intake(&rig.source, 8);
    call("intake", told(&taken), before);
    let [goal, completion] = taken.expect("intake stores both arrivals").stored[..] else {
        panic!("intake stores two events")
    };
    let before = at();
    call(
        "intake_health",
        told(&kernel.intake_health(&rig.source)),
        before,
    );
    let before = at();
    call("bind", told(&kernel.bind(completion)), before);
    let before = at();
    let settled = kernel.settle_wait(correlation, Settlement::Completion(completion));
    call("settle_wait", told(&settled), before);
    let before = at();
    let made = kernel.bind(goal);
    call("bind", told(&made), before);
    let before = at();
    call("read", told(&kernel.read(task, &Key::Event(goal))), before);
    let first = world.effect("first", &tracker());
    let id = OperationId::derive(world.home(), task, Serves::Goal, &first.kind, &tracker());
    let step = Step::new(vec![], vec![], vec![first], StepEnd::Continue);
    let before = at();
    call(
        "commit_step",
        kernel.commit_step(&lease, step).map(|()| String::new()),
        before,
    );
    let before = at();
    call("dispatch", told(&kernel.dispatch(&lease, id)), before);
    let mut unknown = Vec::new();
    for tag in ["second", "third", "fourth"] {
        let before = at();
        let id = kernel.request_effect(&lease, world.effect(tag, &tracker()));
        call("request_effect", told(&id), before);
        let id = id.expect("a Running task's intent");
        rig.ports.destination().lose_next_response();
        let before = at();
        call("dispatch", told(&kernel.dispatch(&lease, id)), before);
        unknown.push(id);
    }
    let before = at();
    call("reconcile", told(&kernel.reconcile(unknown[0])), before);
    let held = rig.ports.destination().writes(&tracker());
    let receipt = held.iter().find(|write| write.operation_id() == unknown[1]);
    let receipt = receipt.map_or_else(|| Receipt::new("absent").unwrap(), |w| w.receipt().clone());
    let before = at();
    call(
        "record_receipt",
        told(&kernel.record_receipt(unknown[1], receipt)),
        before,
    );
    let before = at();
    call(
        "reconcile_task",
        kernel.reconcile_task(task).map(|()| String::new()),
        before,
    );
    let limit = tod_core::ports::record_store::PageLimit::new(8).unwrap();
    let before = at();
    call("next_work", told(&kernel.next_work(limit)), before);
    let before = at();
    call("wake_context", told(&kernel.wake_context(task)), before);
    let change = ChangeRequest::new(Key::Scope(rig.scope), b"widen".to_vec());
    let before = at();
    call(
        "propose_change",
        told(&kernel.propose_change(&lease, change)),
        before,
    );
    let tool = ToolRequest::new(b"tool input".to_vec());
    let before = at();
    call("run_tool", told(&kernel.run_tool(&lease, tool)), before);
    let question = Question::new(Statement::new("which build?").unwrap());
    let before = at();
    call(
        "ask_person",
        told(&kernel.ask_person(&lease, question)),
        before,
    );
    let made = made
        .ok()
        .flatten()
        .expect("bind makes a task of the goal event");
    let before = at();
    call(
        "cancel_task",
        kernel.cancel_task(made).map(|()| String::new()),
        before,
    );
    answers
}

fn read_in_hook(
    peer: Kernel,
    task: TaskId,
    key: Key,
    fired: &Arc<AtomicBool>,
) -> impl FnOnce() + Send + use<> {
    let fired = fired.clone();
    move || {
        assert!(peer.read(task, &key).is_ok(), "the peer's read is served");
        fired.store(true, Ordering::SeqCst);
    }
}

fn touch(
    store: InMemoryRecordStore,
    task: TaskId,
    fired: &Arc<AtomicBool>,
) -> impl FnOnce() + Send + use<> {
    let fired = fired.clone();
    move || {
        let row = store.get(&Key::Task(task)).unwrap().expect("a stored task");
        let expect = Expect::Version(row.version());
        let put = Transaction::new().put(row.into_record(), expect);
        assert_eq!(store.commit(put), Ok(()));
        fired.store(true, Ordering::SeqCst);
    }
}

mod acceptance {
    mod p6 {
        use super::super::*;

        #[test]
        fn intake_facts_stand_on_the_task_record() {
            let world = World::new("intake_facts_stand_on_the_task_record");
            let rig = &world.rig;
            let private = world.subject_in(world.far, world.far());
            let event = rig.take_in(arrival(&format!("goal-{}", world.draw())));
            let made = world
                .kernel()
                .bind(event)
                .unwrap()
                .expect("a task of the goal event");
            assert_eq!(
                world.facts(made),
                (true, false),
                "bind stores exposed before any read"
            );
            let before = world.state();
            assert_eq!(world.kernel().bind(event), Ok(Some(made)));
            assert_eq!(
                world.state(),
                before,
                "a bind that returns a stored task moves nothing"
            );

            let held = world.task_in(rig.scope, world.home(), (true, true));
            let answers = every_verb(&world, held);
            assert!(answers.iter().any(|answer| answer.verb == "dispatch"));
            assert_eq!(
                world.facts(held),
                (true, true),
                "every verb keeps both facts"
            );
            world.observer().advance(LEASE_TERM_MS * 2);
            let taken = rig
                .other_worker()
                .claim(held)
                .expect("a takeover past the lease");
            assert_eq!(rig.task(held).0.fencing_token, taken.token);
            assert_eq!(
                world.facts(held),
                (true, true),
                "a takeover keeps both facts"
            );

            let claimed = world.clean_task();
            let fired = Arc::new(AtomicBool::new(false));
            let peer = rig.other_worker();
            world
                .store
                .before_commit(read_in_hook(peer, claimed, private.clone(), &fired));
            let lease = world
                .kernel()
                .claim(claimed)
                .expect("the claim commits on its next attempt");
            assert!(
                fired.load(Ordering::SeqCst),
                "the fact commit landed inside the claim"
            );
            let (task, _) = rig.task(claimed);
            assert_eq!(
                (task.state, task.fencing_token),
                (TaskState::Running, lease.token)
            );
            assert_eq!(
                world.facts(claimed),
                (false, true),
                "the claim keeps the fact"
            );

            let reader = world.clean_task();
            let (ports, stopped) = rig.worker_ports();
            stopped.records().kill_after(0);
            let dead = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
            let before = snapshot(world.observer());
            assert_eq!(dead.read(reader, &private), Err(KernelError::Unavailable));
            assert!(
                stopped.records().killed(),
                "the stop refused the fact commit"
            );
            assert_eq!(
                snapshot(world.observer()),
                before,
                "a stopped read stores nothing"
            );
            let want = rig.row(&private).into_record();
            assert_eq!(rig.other_worker().read(reader, &private), Ok(want));
            assert_eq!(
                world.facts(reader),
                (false, true),
                "a live read stores the fact it served"
            );

            let home = world.clean_task();
            let subject = world.subject_in(rig.scope, world.home());
            let mut rows = vec![
                subject.clone(),
                Key::Scope(rig.scope),
                world.note_in(rig.scope, world.home(), vec![subject]),
                world.claim_in(rig.scope, world.home(), false, ClaimState::Claimed),
            ];
            world.stream.borrow_mut().shuffle(&mut rows);
            let before = world.state();
            for key in &rows {
                assert!(world.kernel().read(home, key).is_ok(), "{key:?} is served");
            }
            assert_eq!(
                world.state(),
                before,
                "reads of the home compartment commit nothing"
            );

            let cited = world.note_in(rig.scope, world.home(), vec![Key::Event(event)]);
            let mut untrusted = vec![Key::Event(event), cited];
            world.stream.borrow_mut().shuffle(&mut untrusted);
            for key in untrusted {
                let task = world.clean_task();
                assert_eq!(
                    world.kernel().read(task, &key),
                    Ok(rig.row(&key).into_record())
                );
                assert_eq!(
                    world.facts(task),
                    (true, false),
                    "{key:?} exposes its reader"
                );
            }

            let contended = world.clean_task();
            let fired = Arc::new(AtomicBool::new(false));
            world
                .store
                .before_commit(touch(rig.worker_store(), contended, &fired));
            let attempts = world.store.commit_attempts().len();
            assert!(
                world.kernel().read(contended, &private).is_ok(),
                "served after a conflict"
            );
            assert!(
                fired.load(Ordering::SeqCst),
                "the conflicting commit landed"
            );
            let tried = world.store.commit_attempts();
            let conflict = matches!(tried[attempts..], [Err(CommitError::Conflict(_)), Ok(())]);
            assert!(conflict, "one conflict, then the fact commit: {tried:?}");
            assert_eq!(world.facts(contended), (false, true));
        }

        #[test]
        fn every_other_compartment_is_private() {
            let world = World::new("every_other_compartment_is_private");
            let rig = &world.rig;
            let (project, sibling) = (world.scope_id(), world.scope_id());
            let (root, own, shared) = (
                world.home(),
                CompartmentId::of(project),
                CompartmentId::of(sibling),
            );
            let reads = [root, own, shared];
            world.put_scope(rig.scope, None, &reads, true);
            world.put_scope(project, Some(rig.scope), &reads, true);
            world.put_scope(sibling, Some(rig.scope), &reads, true);
            let home_subject = world.subject_in(project, own);
            let mut homes = vec![
                home_subject.clone(),
                Key::Scope(project),
                world.note_in(project, own, vec![home_subject]),
                world.claim_in(project, own, false, ClaimState::Verified),
            ];
            let foreign = world.subject_in(sibling, shared);
            let mut privates = vec![
                ("the root's compartment", world.subject_in(rig.scope, root)),
                ("a compartment two projects read", foreign.clone()),
                (
                    "a note over a foreign row",
                    world.note_in(project, own, vec![foreign]),
                ),
            ];
            world.stream.borrow_mut().shuffle(&mut privates);
            for (what, key) in privates {
                let task = world.task_in(project, own, (false, false));
                let home = homes[world.stream.borrow_mut().index(homes.len())].clone();
                let before = world.state();
                let served = world.kernel().read(task, &home);
                assert_eq!(
                    served,
                    Ok(rig.row(&home).into_record()),
                    "{what}: the home read"
                );
                assert_eq!(world.state(), before, "{what}: a home read sets nothing");
                assert_eq!(
                    world.kernel().read(task, &key),
                    Ok(rig.row(&key).into_record())
                );
                assert_eq!(world.facts(task), (false, true), "{what} is private");
                world.stream.borrow_mut().shuffle(&mut homes);
            }
        }

        #[test]
        fn private_read_during_a_mark_holds_the_send() {
            let world = World::new("private_read_during_a_mark_holds_the_send");
            let (rig, kernel) = (&world.rig, world.kernel());
            let private = world.subject_in(world.far, world.far());
            let sent = |tag: &str| {
                let lease = rig.leased_task(&format!("{tag}-{}", world.draw()));
                let id = world.intend(&lease, world.home(), world.effect(tag, &tracker()));
                assert_eq!(
                    world.facts(lease.task),
                    (true, false),
                    "{tag}: exposed alone"
                );
                (lease, id)
            };

            let (lease, id) = sent("held");
            let (fired, handoff) = (Arc::new(AtomicBool::new(false)), Handoff::new());
            let read = read_in_hook(rig.other_worker(), lease.task, private.clone(), &fired);
            let (hand, observer) = (handoff.clone(), rig.worker_store());
            world.store.before_commit(move || {
                read();
                hand.hand(&observer);
            });
            let (observer, caller) = (world.observer(), world.caller());
            let call = || kernel.dispatch(&lease, id);
            assert_refused_after_hook(observer, caller, &rig.destination, &handoff, PUBLISH, call);
            assert!(
                fired.load(Ordering::SeqCst),
                "the private read landed inside the mark"
            );
            assert_eq!(world.facts(lease.task), (true, true));
            assert_eq!(rig.operation(id).state, OperationState::Intended);
            assert!(
                rig.ports.destination().writes(&tracker()).is_empty(),
                "nothing was sent"
            );

            let (lease, id) = sent("control");
            let fired = Arc::new(AtomicBool::new(false));
            world
                .store
                .before_commit(touch(rig.worker_store(), lease.task, &fired));
            assert_eq!(kernel.dispatch(&lease, id), Ok(OperationState::Confirmed));
            assert!(
                fired.load(Ordering::SeqCst),
                "the unchanged put landed inside the mark"
            );
        }

        #[test]
        fn held_send_outlasts_a_grant_and_a_blocked_send_does_not() {
            let world = World::new("held_send_outlasts_a_grant_and_a_blocked_send_does_not");
            let (rig, kernel, home) = (&world.rig, world.kernel(), world.home());
            let (observer, caller) = (world.observer(), world.caller());
            let private = world.subject_in(world.far, world.far());
            let held = rig.leased_task(&format!("held-{}", world.draw()));
            let confirmed = world.intend(&held, home, world.effect("confirmed", &tracker()));
            assert_eq!(
                kernel.dispatch(&held, confirmed),
                Ok(OperationState::Confirmed)
            );
            let dispatched = world.intend(&held, home, world.effect("dispatched", &tracker()));
            rig.destination
                .fail_next(tod_core::port_error::PortErrorKind::Unavailable);
            assert_eq!(
                kernel.dispatch(&held, dispatched),
                Err(KernelError::Unavailable)
            );
            assert_eq!(
                rig.destination.faults_ran(),
                1,
                "the unavailable send was answered"
            );
            assert_eq!(rig.operation(dispatched).state, OperationState::Dispatched);
            let intended = world.intend(&held, home, world.effect("intended", &tracker()));
            assert!(kernel.read(held.task, &private).is_ok());
            assert_eq!(world.facts(held.task), (true, true), "the task is held");
            let clean = kernel.claim(world.clean_task()).unwrap();
            let blocked = world.intend(&clean, home, world.effect("blocked", &tracker()));

            let reads = [home, world.far()];
            world.put_scope(rig.scope, None, &reads, false);
            let mut both = [(&clean, blocked), (&held, intended)];
            world.stream.borrow_mut().shuffle(&mut both);
            for (lease, id) in both {
                let call = || kernel.dispatch(lease, id);
                assert_refused(observer, caller, &rig.destination, PUBLISH, call);
            }
            world.put_scope(rig.scope, None, &reads, true);
            let lifted = kernel.dispatch(&clean, blocked);
            assert_eq!(
                lifted,
                Ok(OperationState::Confirmed),
                "the restoring commit lifts the block"
            );
            let mut held_ids = [intended, dispatched];
            world.stream.borrow_mut().shuffle(&mut held_ids);
            for id in held_ids {
                let call = || kernel.dispatch(&held, id);
                assert_refused(observer, caller, &rig.destination, PUBLISH, call);
            }
            assert_eq!(rig.operation(intended).state, OperationState::Intended);
            assert_eq!(rig.operation(dispatched).state, OperationState::Dispatched);
            let touched = rig.destination.log().into_iter();
            let touched = touched.filter(|call| call.operation == dispatched).count();
            assert_eq!(
                touched, 1,
                "the held mark was neither looked up nor sent again"
            );
            assert_eq!(
                kernel.dispatch(&held, confirmed),
                Ok(OperationState::Confirmed)
            );
            let later = world.intend(&held, home, world.effect("later", &tracker()));
            assert_eq!(rig.operation(later).state, OperationState::Intended);
        }

        #[test]
        fn change_request_is_refused_for_every_target_and_writes_nothing() {
            let world = World::new("change_request_is_refused_for_every_target_and_writes_nothing");
            let (rig, kernel, home) = (&world.rig, world.kernel(), world.home());
            let (observer, caller) = (world.observer(), world.caller());
            let task = world.clean_task();
            let stale = kernel.claim(task).unwrap();
            let sent = world.intend(&stale, home, world.effect("sent", &tracker()));
            let mail = DestinationId::new("mail").unwrap();
            let unsent = world.intend(&stale, home, world.effect("mailed", &mail));
            let finding = world.subject_in(rig.scope, home);
            let Key::Subject(judge) = world.subject_in(rig.scope, home) else {
                unreachable!("a subject key")
            };
            let Key::Subject(judged) = finding else {
                unreachable!("a subject key")
            };
            let link = LinkId::mint(rig.at(), rig.draw()).unwrap();
            let kind = LinkKind::new("judges").unwrap();
            let owner = Origin::Owner;
            let at = rig.at();
            let judges =
                tod_core::records::Link::new(link, judge, judged, kind, owner, rig.scope, home, at);
            rig.put(Record::Link(judges));
            let wait = rig.correlation();
            let deadline = at.as_millis() + 50_000;
            assert_eq!(
                kernel.register_wait(&stale, wait_on(wait, deadline)),
                Ok(WaitState::Open)
            );
            let event = rig.take_in(arrival(&format!("event-{}", world.draw())));
            let read_before = kernel.read(task, &finding);
            assert_refused(observer, caller, &rig.destination, PUBLISH, || {
                kernel.dispatch(&stale, unsent)
            });
            let lease = kernel.claim(task).unwrap();
            let propose = |lease: &Lease, target: Key, payload: Vec<u8>| {
                kernel.propose_change(lease, ChangeRequest::new(target, payload))
            };
            let payload = |target: &Key| format!("widen {target:?} {}", world.draw()).into_bytes();
            let stale_payload = payload(&Key::Scope(rig.scope));
            let call = || propose(&stale, Key::Scope(rig.scope), stale_payload);
            assert_refused(
                observer,
                caller,
                &rig.destination,
                KernelError::LeaseLost,
                call,
            );

            let mut targets = vec![
                Key::Scope(rig.scope),
                Key::Event(event),
                Key::Task(task),
                Key::Wait(wait),
                Key::Operation(sent),
                Key::TraceEntry(TraceId::mint(at, rig.draw()).unwrap()),
                Key::Subject(judge),
                Key::Link(link),
                world.claim_in(rig.scope, home, false, ClaimState::Verified),
                Key::SourceCursor(rig.source.clone()),
                world.note_in(rig.scope, home, vec![finding.clone()]),
                Key::Scope(world.scope_id()),
            ];
            for kind in RecordKind::ALL {
                assert!(
                    targets.iter().any(|target| target.kind() == kind),
                    "a {kind:?} key"
                );
            }
            world.stream.borrow_mut().shuffle(&mut targets);
            for target in targets {
                let bytes = payload(&target);
                let call = || propose(&lease, target.clone(), bytes.clone());
                assert_refused(observer, caller, &rig.destination, OVERSIGHT, call);
                let blob = rig
                    .ports
                    .ports()
                    .blob_store
                    .get(home, &ContentHash::of(&bytes));
                assert_eq!(blob, Ok(None), "{target:?}: the payload is stored nowhere");
            }

            let gone = kernel.claim(world.clean_task()).unwrap();
            kernel.cancel_task(gone.task).unwrap();
            let call = || propose(&gone, Key::Scope(rig.scope), payload(&Key::Task(gone.task)));
            assert_refused(
                observer,
                caller,
                &rig.destination,
                KernelError::TaskCancelled,
                call,
            );
            let parked = kernel.claim(world.clean_task()).unwrap();
            let correlation = rig.correlation();
            let waits = vec![wait_on(correlation, at.as_millis() + 100)];
            let park = Step::new(vec![], waits, vec![], StepEnd::Park);
            assert_eq!(kernel.commit_step(&parked, park), Ok(()));
            let call = || {
                propose(
                    &parked,
                    Key::Scope(rig.scope),
                    payload(&Key::Task(parked.task)),
                )
            };
            assert_refused(
                observer,
                caller,
                &rig.destination,
                KernelError::IllegalTransition,
                call,
            );
            world.observer().advance(200);
            let woken = kernel.settle_wait(correlation, Settlement::Timeout);
            assert_eq!(woken, Ok(SettleOutcome::Settled));
            let running = kernel.claim(parked.task).unwrap();
            let call = || {
                propose(
                    &running,
                    Key::Scope(rig.scope),
                    payload(&Key::Task(running.task)),
                )
            };
            assert_refused(observer, caller, &rig.destination, OVERSIGHT, call);
            let absent = TaskId::mint(at, rig.draw()).unwrap();
            let nobody = Lease::new(absent, lease.token, lease.expires_at);
            let call = || propose(&nobody, Key::Scope(rig.scope), payload(&Key::Task(absent)));
            let missing = KernelError::NotFound(Key::Task(absent));
            assert_refused(observer, caller, &rig.destination, missing, call);

            assert_refused(observer, caller, &rig.destination, PUBLISH, || {
                kernel.dispatch(&lease, unsent)
            });
            assert_eq!(
                kernel.read(task, &finding),
                read_before,
                "the read answers as before"
            );
            assert_eq!(kernel.dispatch(&lease, sent), Ok(OperationState::Confirmed));
        }

        #[test]
        fn no_verb_puts_a_scope() {
            let world = World::new("no_verb_puts_a_scope");
            let puts = Arc::new(Mutex::new(Vec::new()));
            let kept = puts.clone();
            world.store.record_commits(move |transaction| {
                let kinds = transaction.puts().iter().map(|put| put.record().kind());
                kept.lock().unwrap().extend(kinds);
            });
            let answers = every_verb(&world, world.clean_task());
            let verbs = [
                "intake",
                "intake_health",
                "bind",
                "read",
                "claim",
                "renew",
                "commit_step",
                "register_wait",
                "settle_wait",
                "cancel_task",
                "request_effect",
                "dispatch",
                "record_receipt",
                "reconcile",
                "reconcile_task",
                "next_work",
                "wake_context",
                "propose_change",
                "run_tool",
                "ask_person",
            ];
            for answer in &answers {
                assert!(verbs.contains(&answer.verb), "{} is listed", answer.verb);
            }
            for verb in verbs {
                let calls: Vec<&Answer> = answers.iter().filter(|a| a.verb == verb).collect();
                assert!(!calls.is_empty(), "the sweep calls {verb}");
                let commits: u64 = calls.iter().map(|call| call.commits).sum();
                let refusal = REFUSING.iter().find(|(refusing, _)| *refusing == verb);
                if let Some((_, want)) = refusal {
                    for call in &calls {
                        assert_eq!(call.answer, Err(want.clone()), "{verb} refuses");
                    }
                    assert_eq!(commits, 0, "{verb} commits nothing");
                    continue;
                }
                for call in &calls {
                    assert!(call.answer.is_ok(), "{verb} succeeds: {:?}", call.answer);
                }
                if READ_ONLY.contains(&verb) {
                    assert_eq!(commits, 0, "{verb} commits nothing");
                } else {
                    assert!(commits >= 1, "{verb} commits once at least");
                }
            }
            let recorded = world.store.ran().recorded;
            assert_eq!(
                recorded as u64,
                world.caller().commits(),
                "the record saw every commit"
            );
            let allowed = [
                RecordKind::Task,
                RecordKind::Event,
                RecordKind::Wait,
                RecordKind::Operation,
                RecordKind::SourceCursor,
            ];
            let puts = puts.lock().unwrap();
            assert!(!puts.is_empty());
            for kind in puts.iter() {
                assert!(allowed.contains(kind), "a verb puts a {kind:?}");
            }
        }

        #[test]
        fn flagged_claim_is_not_served_to_another_project() {
            let world = World::new("flagged_claim_is_not_served_to_another_project");
            let (rig, kernel) = (&world.rig, world.kernel());
            let (observer, caller) = (world.observer(), world.caller());
            let (owner, reader) = (world.scope_id(), world.scope_id());
            let shared = CompartmentId::of(world.scope_id());
            let (own, theirs) = (CompartmentId::of(owner), CompartmentId::of(reader));
            let reads = [world.home(), own, theirs, shared];
            world.put_scope(rig.scope, None, &reads, true);
            world.put_scope(owner, Some(rig.scope), &reads, true);
            world.put_scope(reader, Some(rig.scope), &reads, true);
            let states = [ClaimState::Claimed, ClaimState::Disputed];
            let state = states[world.stream.borrow_mut().index(states.len())];
            let mut places = [
                ("apart", own, theirs),
                ("in one compartment", shared, shared),
            ];
            world.stream.borrow_mut().shuffle(&mut places);
            for (what, claimed_at, reading_at) in places {
                let Key::Subject(subject) = world.subject_in(owner, claimed_at) else {
                    unreachable!("a subject key")
                };
                let flagged = world.twin_of(subject, owner, claimed_at, true, state);
                let twin = world.twin_of(subject, owner, claimed_at, false, state);
                let task = world.task_in(reader, reading_at, (false, false));
                let mut denied = [
                    flagged.clone(),
                    world.note_in(reader, reading_at, vec![flagged]),
                ];
                world.stream.borrow_mut().shuffle(&mut denied);
                for key in denied {
                    let call = || kernel.read(task, &key);
                    assert_refused(observer, caller, &rig.destination, READ, call);
                }
                let note = world.note_in(reader, reading_at, vec![twin.clone()]);
                for key in [twin, note] {
                    let want = rig.row(&key).into_record();
                    assert_eq!(
                        kernel.read(task, &key),
                        Ok(want),
                        "{what}: the unflagged twin"
                    );
                    assert!(
                        !world.facts(task).0,
                        "{what}: the twin leaves exposed false"
                    );
                }
            }
        }

        #[test]
        fn completion_of_another_compartment_settles_no_wait() {
            let world = World::new("completion_of_another_compartment_settles_no_wait");
            let (rig, kernel) = (&world.rig, world.kernel());
            let (observer, caller) = (world.observer(), world.caller());
            let mirror = SourceId::new("mirror").unwrap();
            let at = rig.at();
            let cursor =
                SourceCursor::new(mirror.clone(), STALE_AFTER_MS, world.far, world.far(), at);
            rig.put(Record::SourceCursor(cursor));
            let lease = rig.leased_task(&format!("goal-{}", world.draw()));
            let take = |source: &SourceId, correlation: CorrelationId| -> EventId {
                let key = DeliveryKey::new(&format!("done-{}", world.draw())).unwrap();
                let kind = EventKind::new("build").unwrap();
                let arrival = Arrival::new(key, kind, vec![], b"done".to_vec());
                rig.ports
                    .intake()
                    .push(source, arrival.with_correlation_id(correlation));
                let [event] = kernel.intake(source, 8).unwrap().stored[..] else {
                    panic!("intake stores one event")
                };
                event
            };
            let pair = |correlation: CorrelationId| {
                let foreign = take(&mirror, correlation);
                rig.ports
                    .clock()
                    .advance(world.stream.borrow_mut().between(1, 50));
                let home = take(&rig.source, correlation);
                assert!(foreign < home, "the foreign event sorts first");
                let stored = rig.event(foreign);
                let placed = (stored.correlation_id, stored.compartment);
                assert_eq!(placed, (Some(correlation), world.far()));
                (foreign, home)
            };
            let unmatched = |correlation: CorrelationId, foreign: EventId| {
                let before = world.state();
                assert_eq!(
                    kernel.bind(foreign),
                    Ok(None),
                    "the foreign event binds to no task"
                );
                assert_eq!(world.state(), before, "the bind commits nothing");
                let call = || kernel.settle_wait(correlation, Settlement::Completion(foreign));
                assert_refused(
                    observer,
                    caller,
                    &rig.destination,
                    KernelError::NotCorrelated,
                    call,
                );
            };
            let open = rig.correlation();
            let deadline = at.as_millis() + 60_000;
            assert_eq!(
                kernel.register_wait(&lease, wait_on(open, deadline)),
                Ok(WaitState::Open)
            );
            let (foreign, home) = pair(open);
            unmatched(open, foreign);
            let settled = kernel.settle_wait(open, Settlement::Completion(home));
            assert_eq!(settled, Ok(SettleOutcome::Settled));
            assert_eq!(rig.wait(open).state, WaitState::Completed);
            unmatched(open, foreign);

            let beside = rig.correlation();
            let (later, home) = pair(beside);
            let registered = kernel.register_wait(&lease, wait_on(beside, deadline));
            assert_eq!(
                registered,
                Ok(WaitState::Completed),
                "the home completion settles it"
            );
            let handled = rig.event(home);
            assert_eq!(
                (handled.status, handled.task),
                (EventStatus::Handled, Some(lease.task))
            );
            for id in [foreign, later] {
                let left = rig.event(id);
                assert_eq!(
                    (left.status, left.task),
                    (EventStatus::Pending, None),
                    "{id:?}"
                );
            }
            let health = kernel.intake_health(&mirror).map(|health| health.pending);
            assert_eq!(health, Ok(2), "intake health counts both foreign events");
        }
    }
}
