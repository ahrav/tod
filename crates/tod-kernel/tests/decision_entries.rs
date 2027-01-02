//! The entries of a decision of the host and of an error that settles no operation: ahead of a run's answer, in the
//! commit of a stand, a timeout and a cancel, and at a wake that an error ends.

mod support;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use support::{Hooked, Rig, START, locked, peer_put, tracker, wait_on};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::compute::{Compute, Instance, LiveInstance};
use tod_core::ports::destination::Destination;
use tod_core::ports::intake::Arrival;
use tod_core::ports::record_store::{
    CommitError, Expect, IndexEntry, PageLimit, Record, RecordStore, Transaction,
};
use tod_core::ports::runner::{
    FailedCall, InMemoryRunner, PeerMove, RunPoll, Runner, ScriptedPeer, Submitted,
};
use tod_core::ports::sandbox::COMMAND_V1;
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Authority, Budget, Cause, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryKey,
    DestinationId, EffectKind, EventId, EventKind, FaultClass, InstructionVersion, Key,
    ModelVersion, Operation, OperationState, Outcome, PayloadRef, Receipt, Scope, ScopeId,
    Statement, SubjectId, TaskId, Timestamp, TraceEntry, WaitState,
};
use tod_core::run::{RunRefusal, RunReply, RunRequest};
use tod_core::verbs::{
    EffectRequest, LEASE_TERM_MS, ModelPolicy, ProviderPolicy, Question, RESTART_BOUND,
    SettleOutcome, Settlement, Step, StepEnd, ToolRequest, rest_ms,
};
use tod_kernel::{EndCause, KernelError, PassKind, RunLimits, Worker};

const ROOMY: u64 = 1 << 50;

struct Asks(VecDeque<RunRequest>);

impl ScriptedPeer for Asks {
    fn next(&mut self, _: Option<&RunReply>) -> PeerMove {
        self.0.pop_front().map_or(PeerMove::Hang, PeerMove::Ask)
    }
}

/// Keeps each reply that the worker hands over beside the decision entries that read as stored at that call.
struct Watched {
    inner: InMemoryRunner,
    rows: Arc<dyn RecordStore>,
    answers: Mutex<Vec<(RunReply, Vec<TraceEntry>)>>,
    stops: Mutex<usize>,
}

fn decisions(rows: &dyn RecordStore) -> Vec<TraceEntry> {
    let kinds = ["refused", "restart-bound", "timeout", "cancel", "wake"];
    let scanned = rows.scan(tod_core::ports::record_store::RecordKind::TraceEntry);
    let entries = scanned
        .unwrap()
        .into_iter()
        .map(|row| match row.into_record() {
            Record::TraceEntry(entry) => entry,
            other => panic!("{other:?} under a trace entry key"),
        });
    let gone = |entry: &TraceEntry| matches!(&entry.outcome, Some(Outcome::Failed { code, .. }) if code.as_str() == "destination-unavailable");
    let ours = |entry: &TraceEntry| kinds.contains(&entry.kind.as_str()) || gone(entry);
    entries.filter(ours).collect()
}

impl Runner for Watched {
    fn submit(&self, run: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        self.inner.submit(run, task)
    }

    fn poll(&self, run: CorrelationId, task: TaskId) -> Result<RunPoll, PortError> {
        self.inner.poll(run, task)
    }

    fn answer(
        &self,
        run: CorrelationId,
        task: TaskId,
        seq: u64,
        reply: RunReply,
    ) -> Result<(), PortError> {
        let stored = decisions(&*self.rows);
        locked(&self.answers).push((reply.clone(), stored));
        self.inner.answer(run, task, seq, reply)
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        *locked(&self.stops) += 1;
        self.inner.stop(run, task)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Under {
    Model,
    Provider,
}

fn call(under: Under) -> RunRequest {
    match under {
        Under::Model => RunRequest::ModelCall(b"turn".to_vec()),
        Under::Provider => RunRequest::ProviderCall(b"turn".to_vec()),
    }
}

fn intent(to: DestinationId) -> EffectRequest {
    EffectRequest::new(EffectKind::new("comment").unwrap(), to, b"x".to_vec())
}

fn effect() -> RunRequest {
    RunRequest::RequestEffect(intent(tracker()))
}

fn step(effects: Vec<EffectRequest>, then: StepEnd) -> RunRequest {
    RunRequest::CommitStep(Step::new(vec![], vec![], effects, then))
}

fn tool() -> RunRequest {
    RunRequest::RunTool(ToolRequest::new(vec![COMMAND_V1]))
}

/// A task that `bind` made for an event with a subject, and a worker of its own over the rig's rows.
struct World {
    rig: Rig,
    store: Arc<Hooked>,
    runner: Arc<Watched>,
    worker: Worker,
    task: TaskId,
}

impl World {
    fn over(
        under: Under,
        budget: u64,
        asks: Vec<RunRequest>,
        bend: impl FnOnce(&mut Ports),
    ) -> Self {
        let rig = Rig::new();
        let subject = SubjectId::mint(rig.at(), rig.draw()).unwrap();
        let (key, kind) = (DeliveryKey::new("goal"), EventKind::new("build"));
        let goal = Arrival::new(key.unwrap(), kind.unwrap(), vec![subject], b"goal".to_vec());
        let task = rig.kernel.bind(rig.take_in(goal)).unwrap().unwrap();
        let store = Hooked::over(rig.worker_store());
        let host = rig.ports.worker();
        host.clock().set(rig.at());
        let mut ports = host.ports();
        ports.record_store = store.clone();
        ports.destination = rig.destination.sharing("worker", vec![]);
        bend(&mut ports);
        let runner = Arc::new(Watched {
            inner: InMemoryRunner::default(),
            rows: Arc::new(rig.worker_store()),
            answers: Mutex::default(),
            stops: Mutex::default(),
        });
        let peer = move |_| Box::new(Asks(asks.clone().into())) as Box<dyn ScriptedPeer>;
        runner.inner.on_submit(Box::new(peer));
        let limits = RunLimits::new(200, 600_000, PageLimit::new(4).unwrap());
        let worker = Worker::new(ports, runner.clone(), vec![], limits).unwrap();
        let (model, rules) = (ModelVersion::new("m"), InstructionVersion::new("r"));
        let (model, rules) = (model.unwrap(), rules.unwrap());
        let budget = Cost::from_billionths(budget);
        let worker = match under {
            Under::Model => {
                let policy = ModelPolicy::new(model, rules, b"rules".to_vec(), 64);
                worker.with_model(policy, budget)
            }
            Under::Provider => worker.with_provider(ProviderPolicy::new(model, rules, 64), budget),
        };
        let world = Self {
            rig,
            store,
            runner,
            worker,
            task,
        };
        world.scope(|scope| scope.budget = capped(ROOMY));
        world
    }

    fn started(under: Under, budget: u64, asks: Vec<RunRequest>) -> Self {
        let mut world = Self::over(under, budget, asks, |_| {});
        assert_eq!(world.did(), PassKind::Claimed);
        assert_eq!(world.did(), PassKind::Started);
        world
    }

    fn did(&mut self) -> PassKind {
        self.worker.pass().did
    }

    fn changed(&self, change: impl FnOnce(&mut Scope)) -> Record {
        let key = Key::Scope(self.rig.scope);
        let Record::Scope(mut scope) = self.rig.row(&key).into_record() else {
            panic!("a scope row")
        };
        change(&mut scope);
        Record::Scope(scope)
    }

    fn scope(&self, change: impl FnOnce(&mut Scope)) {
        self.rig.put(self.changed(change));
    }

    /// Each of the next eight commits of the worker conflicts on the task's row.
    fn contend(&self) {
        for _ in 0..8 {
            let task = self.rig.task(self.task).0;
            let (rows, key) = (self.rig.worker_store(), Key::Task(self.task));
            self.store.before_commit(move || {
                let row = rows.get(&key).unwrap().unwrap();
                let expect = Expect::Version(row.version());
                let put = Transaction::new().put(Record::Task(task), expect);
                assert_eq!(rows.commit(put), Ok(()));
            });
        }
    }

    fn hold(&self) {
        let (mut task, _) = self.rig.task(self.task);
        (task.exposed, task.read_private) = (true, true);
        self.rig.put(Record::Task(task));
    }

    /// The next answer, and the decision entries that stood at its call.
    #[track_caller]
    fn answered(&mut self) -> (RunReply, Vec<TraceEntry>) {
        let did = self.did();
        assert!(matches!(did, PassKind::Relayed(_)), "{did:?}");
        locked(&self.runner.answers).pop().expect("an answer")
    }

    fn operation(&self) -> Option<Operation> {
        let entry = IndexEntry::OperationTask(self.task);
        let rows = self.rig.observer();
        let page = rows.records_with(&entry, None, PageLimit::MAX).unwrap();
        page.into_iter().next().map(|row| match row.into_record() {
            Record::Operation(operation) => operation,
            other => panic!("{other:?} among a task's operations"),
        })
    }

    /// `entry` names the task's first entry as its cause, which names the event that started the task. It has no
    /// cost and no text, stands where the task stands, and has the outcome that `fault` gives.
    #[track_caller]
    fn holds(&self, entry: &TraceEntry, kind: &str, fault: Option<(FaultClass, &str)>) {
        let first = self.rig.entry(self.task, "bind", &[]);
        let Cause::By(Key::Event(event)) = first.cause else {
            panic!("the first entry names no event: {first:?}")
        };
        assert_eq!(self.rig.event(event).task, Some(self.task), "{kind}");
        assert_eq!(entry.cause, Cause::By(Key::TraceEntry(first.id)), "{kind}");
        assert_eq!((entry.task, entry.kind.as_str()), (self.task, kind));
        let empty = PayloadRef::Stored(ContentHash::of(&[]));
        assert_eq!((&entry.payload_ref, entry.cost.billionths()), (&empty, 0));
        let row = self.rig.task(self.task).0;
        let placed = (entry.scope, entry.compartment);
        assert_eq!(placed, (row.scope, row.compartment), "{kind}");
        let found = match &entry.outcome {
            Some(Outcome::Failed { class, code }) => Some((*class, code.as_str())),
            Some(Outcome::Completed) => None,
            None => panic!("{kind} has no outcome"),
        };
        assert_eq!(found, fault, "{kind}");
    }

    /// One request is answered with `wire`, and its one entry of `ground` stood at the call. The entry belongs to
    /// the run that asked, and its inputs hold the operation of a send alone.
    #[track_caller]
    fn refused(&mut self, ground: &str, wire: RunRefusal, sends: bool) {
        let before = decisions(self.rig.observer());
        let (reply, mut stood) = self.answered();
        assert_eq!(reply, RunReply::Refused(wire), "{ground}");
        assert_eq!(stood, decisions(self.rig.observer()), "{ground}");
        stood.retain(|entry| !before.contains(entry));
        let [entry] = &stood[..] else {
            panic!("{ground}: one entry more: {stood:?}")
        };
        self.holds(entry, "refused", Some((FaultClass::DeniedByPolicy, ground)));
        let begun = self.rig.entry(self.task, "checkpoint", &[]);
        assert_eq!(entry.run, begun.run, "{ground}: the run that asked");
        let sent = self.operation().filter(|_| sends);
        let named: Vec<Key> = sent.map(|row| Key::Operation(row.id)).into_iter().collect();
        assert_eq!(entry.inputs, named, "{ground}");
        assert_eq!(!named.is_empty(), sends, "{ground}");
    }
}

fn capped(cap: u64) -> Budget {
    Budget::capped_at(Cost::from_billionths(cap))
}

fn closed(scope: &mut Scope) {
    scope.authority = Authority::empty().with_read(CompartmentId::of(scope.id));
}

fn blind(scope: &mut Scope) {
    scope.authority = Authority::empty();
}

type Arm = fn(&World);

const NONE: Arm = |_| {};
const PAUSE: Arm = |world| world.rig.pause();
const ORPHAN: Arm = |world| {
    let absent = ScopeId::mint(world.rig.at(), world.rig.draw()).unwrap();
    world.scope(|scope| scope.parent = Some(absent));
};

/// Each row's requests ahead of its last are served, `arm` runs, and the last one is refused.
#[test]
fn each_ground_of_a_refused_call_and_step_has_its_entry_at_the_one_call_of_answer() {
    use RunRefusal::{Denied, Invalid, Quiet};
    const REVOKED_INSIDE: Arm = |world| {
        let edit = Mutex::new(Some(peer_put(&world.rig, world.changed(blind))));
        world.rig.ports.model_access().on_call(Box::new(move || {
            if let Some(edit) = locked(&edit).take() {
                edit();
            }
        }));
    };
    let at = Timestamp::from_millis(START);
    let open = wait_on(CorrelationId::mint(at, 9).unwrap(), START + 60_000);
    let wait = || RunRequest::RegisterWait(open.clone());
    let sends = |then| step(vec![intent(tracker())], then);
    let finish = || step(vec![], StepEnd::Finish);
    let question = Question::new(Statement::new("which?").unwrap());
    type Row = (&'static str, RunRefusal, Under, u64, Vec<RunRequest>, Arm);
    let mut rows: Vec<Row> = Vec::new();
    for (under, other) in [
        (Under::Model, Under::Provider),
        (Under::Provider, Under::Model),
    ] {
        let one = || vec![call(under)];
        rows.extend([
            ("paused", Denied, under, 0, one(), PAUSE),
            ("cap", Denied, under, 0, one(), |world| {
                world.scope(|scope| scope.budget = capped(1));
            }),
            ("authority", Denied, under, 0, one(), |world| {
                world.scope(blind)
            }),
            ("authority", Denied, under, 0, one(), REVOKED_INSIDE),
            ("no-policy", Invalid, other, 0, one(), NONE),
            (
                "wait-budget",
                Quiet,
                under,
                0,
                vec![wait(), call(under)],
                NONE,
            ),
            (
                "wait-budget",
                Quiet,
                under,
                1,
                vec![wait(), call(under)],
                NONE,
            ),
            ("paused", Denied, under, 0, vec![tool()], PAUSE),
            (
                "evidence",
                Invalid,
                under,
                0,
                vec![sends(StepEnd::Continue), finish()],
                NONE,
            ),
            ("protected-check", Invalid, under, 0, vec![finish()], ORPHAN),
        ]);
        let ask = RunRequest::AskPerson(question.clone());
        for asked in [effect(), tool(), ask, sends(StepEnd::Continue)] {
            let asks = vec![wait(), call(under), asked];
            rows.push(("reads-and-plans", Quiet, under, ROOMY, asks, NONE));
        }
    }
    for (ground, wire, under, budget, asks, arm) in rows {
        let ahead = asks.len() - 1;
        let mut world = World::started(under, budget, asks);
        for _ in 0..ahead {
            let (reply, stood) = world.answered();
            assert!(
                !matches!(reply, RunReply::Refused(_)),
                "{ground}: {reply:?}"
            );
            assert_eq!(stood, [], "{ground}: a served request has no decision");
        }
        arm(&world);
        world.refused(ground, wire, false);
    }
}
#[test]
fn each_ground_of_a_denied_send_has_its_entry_with_the_operation() {
    let owner = DestinationId::new("owner").unwrap();
    let arms: [(&str, DestinationId, Arm); 5] = [
        ("paused", tracker(), PAUSE),
        ("no-chain", tracker(), ORPHAN),
        ("publish", tracker(), |world| world.scope(closed)),
        ("held", tracker(), World::hold),
        ("envelope", owner, |world| {
            let peer = world.rig.worker_store();
            let grant = DestinationId::new("owner").unwrap();
            world.scope(|scope| scope.authority = scope.authority.clone().with_publish(grant));
            let unread = world.rig.ports.ports().blob_store;
            let home = CompartmentId::of(world.rig.scope);
            let bare = unread.put(home, b"no envelope").unwrap();
            world.store.record_commits(move |applied| {
                for put in applied.puts() {
                    if let Record::Operation(mut operation) = put.record().clone() {
                        operation.payload_hash = bare;
                        let put = Record::Operation(operation);
                        let put = Transaction::new().put(put, Expect::Version(1));
                        assert_eq!(peer.commit(put), Ok(()));
                    }
                }
            });
        }),
    ];
    for (ground, to, arm) in arms {
        let asks = vec![RunRequest::RequestEffect(intent(to))];
        let mut world = World::started(Under::Model, 0, asks);
        arm(&world);
        world.refused(ground, RunRefusal::Denied, true);
        assert_eq!(world.rig.destination.log(), [], "{ground}: nothing is sent");
        let state = world.operation().map(|row| row.state);
        assert_eq!(state, Some(OperationState::Intended), "{ground}");
    }
}

/// The task is held and lacks the grant. The grant comes back behind the mark's judgment and ahead of the entry.
#[test]
fn a_grant_that_comes_back_behind_the_mark_leaves_the_ground_that_was_judged() {
    let mut world = World::started(Under::Model, 0, vec![effect(), effect()]);
    let open = world.changed(|_| {});
    world.scope(closed);
    world.hold();
    world.refused("publish", RunRefusal::Denied, true);
    // The second request puts its intent again, so the grant waits for the commit behind that one.
    world.store.before_commit(peer_put(&world.rig, open));
    world.store.before_commit(|| {});
    world.refused("publish", RunRefusal::Denied, true);
    let ran = world.store.ran().before_commit;
    assert_eq!(ran, 2, "the grant came back ahead of the entry");
    let denial = world.rig.kernel.publish_denial(world.task, &tracker());
    assert_eq!(denial, Ok(Some(tod_core::verbs::Denial::Hold)));
}

/// The first pass of the mark lacks the grant over rows that then move. A later pass finds it and meets eight
/// conflicts, so the answer is no decision, and the ground of the first pass is no one's.
#[test]
fn a_denial_over_rows_that_moved_leaves_no_entry() {
    let mut world = World::started(Under::Model, 0, vec![effect(), effect()]);
    let open = world.changed(|_| {});
    world.scope(closed);
    world.refused("publish", RunRefusal::Denied, true);
    world.contend();
    world.store.before_commit(|| {});
    let scope = Key::Scope(world.rig.scope);
    world.store.after_get(scope, peer_put(&world.rig, open));
    let (reply, stood) = world.answered();
    assert_eq!(reply, RunReply::Refused(RunRefusal::OutcomeUnknown));
    assert_eq!(world.store.ran().after_get, 1, "the grant came back");
    assert_eq!(stood.len(), 1, "the first request's entry alone");
}

/// With no entry that the store shows, the worker calls no `answer` and stops the run.
#[test]
fn a_refusal_whose_entry_is_not_shown_by_the_store_is_answered_by_nothing() {
    let paused = || {
        let world = World::started(Under::Provider, 0, vec![call(Under::Provider)]);
        world.rig.pause();
        world
    };
    let made = |world: &World| world.store.commit_attempts().len();
    let behind = |world: &World, then: fn(&Hooked, &TraceEntry, &dyn RecordStore)| {
        let (store, peer) = (Arc::downgrade(&world.store), world.rig.worker_store());
        world.store.record_commits(move |applied| {
            let [put] = applied.puts() else { return };
            if let Record::TraceEntry(entry) = put.record() {
                then(&store.upgrade().unwrap(), entry, &peer);
            }
        });
        world.store.lose_commit_reply_after(0);
    };
    type Cut<'a> = &'a dyn Fn(&World);
    let cuts: [(&str, EndCause, usize, Cut<'_>); 6] = [
        ("a refused commit", EndCause::AnswerFailed, 0, &|world| {
            world
                .store
                .refuse_attempt_after(made(world), CommitError::Invalid);
        }),
        (
            "an unknown commit that did not apply",
            EndCause::AnswerFailed,
            0,
            &|world| {
                world
                    .store
                    .refuse_attempt_after(made(world), CommitError::Unavailable);
            },
        ),
        ("a takeover", EndCause::LeaseLost, 0, &|world| {
            let (peer, rows, task) = (
                world.rig.other_worker(),
                world.rig.worker_store(),
                world.task,
            );
            let resumed = peer_put(&world.rig, world.rig.store_scope(None));
            world.store.before_commit(move || {
                resumed();
                rows.advance(2 * LEASE_TERM_MS);
                peer.claim(task).expect("a claim past the expiry");
            });
        }),
        ("a cancel", EndCause::LeaseLost, 0, &|world| {
            let (peer, task) = (world.rig.other_worker(), world.task);
            world
                .store
                .before_commit(move || peer.cancel_task(task).unwrap());
        }),
        ("another entry", EndCause::AnswerFailed, 1, &|world| {
            behind(world, |_, entry, peer| {
                let mut other = entry.clone();
                other.outcome = Some(Outcome::Completed);
                let put = Transaction::new().put(Record::TraceEntry(other), Expect::Version(1));
                assert_eq!(peer.commit(put), Ok(()));
            });
        }),
        ("an unread entry", EndCause::AnswerFailed, 1, &|world| {
            behind(world, |store, entry, _| {
                store.fail_get_of(Key::TraceEntry(entry.id), PortErrorKind::Unavailable);
            });
        }),
    ];
    for (name, cause, stored, cut) in cuts {
        let mut world = paused();
        cut(&world);
        assert_eq!(world.did(), PassKind::Ended(cause), "{name}");
        assert_eq!(*locked(&world.runner.answers), [], "{name}: no answer");
        assert_eq!(
            *locked(&world.runner.stops),
            1,
            "{name}: the run is stopped"
        );
        let mut found = decisions(world.rig.observer());
        found.retain(|entry| entry.kind.as_str() == "refused");
        assert_eq!(found.len(), stored, "{name}");
    }
    let mut world = paused();
    behind(&world, |_, _, _| {});
    world.refused("paused", RunRefusal::Denied, false);
    assert_eq!(
        world.store.commit_attempts().last(),
        Some(&Err(CommitError::Unavailable))
    );
    assert_eq!(
        *locked(&world.runner.stops),
        0,
        "an entry that reads back equal releases the answer"
    );
}

/// A stand keeps one entry across its rests, and a step sets the count back, so the next stand has its own.
#[test]
fn each_stand_at_the_restart_bound_has_one_entry_with_its_note() {
    let rig = Rig::new();
    let task = rig.leased_task("goal").task;
    let clock = rig.observer();
    let stands = || {
        let mut found = decisions(clock);
        found.retain(|entry| entry.kind.as_str() == "restart-bound");
        found
    };
    for stand in 1..=2 {
        while rig.task(task).0.grants_since_step < RESTART_BOUND {
            clock.advance(LEASE_TERM_MS + 1);
            rig.kernel.claim(task).expect("a grant below the bound");
        }
        clock.advance(LEASE_TERM_MS + 1);
        for _ in 0..2 {
            assert_eq!(rig.kernel.claim(task), Err(KernelError::RestartBound));
            assert_eq!(stands().len(), stand, "one entry for each stand");
        }
        clock.advance(rest_ms(RESTART_BOUND));
        let lease = rig.kernel.claim(task).expect("a grant behind the rest");
        clock.advance(LEASE_TERM_MS + 1);
        assert_eq!(rig.kernel.claim(task), Err(KernelError::RestartBound));
        assert_eq!(stands().len(), stand, "a later rest of the same stand");
        let on = Step::new(vec![], vec![], vec![], StepEnd::Continue);
        assert_eq!(rig.kernel.commit_step(&lease, on), Ok(()));
    }
    let mut notes = Vec::new();
    for entry in stands() {
        let [note @ Key::Note(_), held] = &entry.inputs[..] else {
            panic!("the note and the task: {entry:?}")
        };
        assert_eq!(held, &Key::Task(task));
        let Record::Note(row) = rig.row(note).into_record() else {
            panic!("a note under {note:?}")
        };
        assert_eq!(entry.created_at, row.created_at, "the note's own commit");
        let first = rig.entry(task, "bind", &[]).id;
        assert_eq!(entry.cause, Cause::By(Key::TraceEntry(first)));
        notes.push(note.clone());
    }
    assert_ne!(notes[0], notes[1], "two stands, two notes");
}

/// A timeout's entry and a cancel's entry carry the time of their commits. An offer behind them puts none.
#[test]
fn a_repeated_offer_and_a_second_cancel_put_no_entry() {
    let rig = Rig::new();
    let (lease, clock) = (rig.leased_task("goal"), rig.observer());
    let [timed, done] = [rig.correlation(), rig.correlation()];
    for wait in [timed, done] {
        let request = wait_on(wait, START + 1_000);
        rig.kernel.register_wait(&lease, request).unwrap();
    }
    let completion = |wait| {
        let arrival = support::arrival(&format!("{wait:?}")).with_correlation_id(wait);
        Settlement::Completion(rig.take_in(arrival))
    };
    let settle = |wait, offer| rig.kernel.settle_wait(wait, offer);
    let early = settle(timed, Settlement::Timeout);
    assert_eq!(early, Err(KernelError::NotDue));
    assert_eq!(settle(done, completion(done)), Ok(SettleOutcome::Settled));
    assert_eq!(decisions(clock), [], "an early offer and a completion");
    clock.advance(1_500);
    let settled = settle(timed, Settlement::Timeout);
    assert_eq!(settled, Ok(SettleOutcome::Settled));
    let ended = |kind, input| (rig.entry(lease.task, kind, &[input]), clock.now().unwrap());
    let (timeout, at) = ended("timeout", Key::Wait(timed));
    assert_eq!(timeout.created_at, at);
    clock.advance(1);
    let already = Ok(SettleOutcome::AlreadySettled(WaitState::TimedOut));
    assert_eq!(settle(timed, Settlement::Timeout), already);
    assert_eq!(settle(timed, completion(timed)), already);
    assert_eq!(decisions(clock), std::slice::from_ref(&timeout));
    rig.kernel.cancel_task(lease.task).unwrap();
    let (cancel, at) = ended("cancel", Key::Task(lease.task));
    assert_eq!(cancel.created_at, at);
    clock.advance(1);
    rig.kernel.cancel_task(lease.task).unwrap();
    let mut both = vec![timeout, cancel];
    both.sort_by_key(|entry| entry.id);
    assert_eq!(decisions(clock), both);
}

#[test]
fn an_unavailable_send_has_its_entry_and_a_later_receipt_its_own() {
    let asks = vec![effect(), effect()];
    let mut world = World::over(Under::Model, 0, asks, |ports| {
        ports.destination = Arc::new(Down(ports.clone()));
    });
    assert_eq!(world.did(), PassKind::Claimed);
    assert_eq!(world.did(), PassKind::Started);
    let gone = Some((FaultClass::Unavailable, "destination-unavailable"));
    for sent in 1..=2 {
        // The first request fails at its `deliver`, and the second at the `lookup` ahead of a send again.
        let (reply, stood) = world.answered();
        assert_eq!(reply, RunReply::Refused(RunRefusal::OutcomeUnknown));
        assert_eq!(stood.len(), sent, "one entry for each request");
        let operation = world.operation().expect("the intent");
        assert_eq!(operation.state, OperationState::Dispatched);
        for entry in &stood {
            world.holds(entry, "send", gone);
            assert_eq!(entry.inputs, [Key::Operation(operation.id)]);
        }
    }
    let id = world.operation().expect("the intent").id;
    let receipt = Receipt::new("late").unwrap();
    let confirmed = world.rig.kernel.record_receipt(id, receipt);
    assert_eq!(confirmed, Ok(OperationState::Confirmed));
    let gone = "send Unavailable destination-unavailable";
    let left = "send UnknownOutcome mark-without-outcome";
    let want = support::entry_set(&[gone, gone, left, "receipt completed"]);
    assert_eq!(world.rig.outcome_entries(id), want);
}

/// Every call that a wake makes on these ports fails as unavailable.
struct Down(Ports);

fn down<T>() -> Result<T, PortError> {
    Err(PortError::new(PortErrorKind::Unavailable, "down"))
}

impl Destination for Down {
    fn deliver(&self, _: &Operation, _: &[u8]) -> Result<Receipt, PortError> {
        down()
    }

    fn lookup(&self, _: &Operation) -> Result<Option<Receipt>, PortError> {
        down()
    }
}

impl Compute for Down {
    fn provision(&self, owner: TaskId, until: Timestamp) -> Result<Instance, PortError> {
        self.0.compute.provision(owner, until)
    }

    fn held(&self, _: TaskId) -> Result<Vec<LiveInstance>, PortError> {
        down()
    }

    fn release(&self, instance: Instance) -> Result<(), PortError> {
        self.0.compute.release(instance)
    }
}

impl BlobStore for Down {
    fn put(&self, _: CompartmentId, _: &[u8]) -> Result<ContentHash, PortError> {
        down()
    }

    fn get(&self, _: CompartmentId, _: &ContentHash) -> Result<Option<Vec<u8>>, PortError> {
        down()
    }
}

/// An earlier holder leaves a dispatched operation and a tool call whose instance is gone.
#[test]
fn each_port_whose_failure_ends_a_wake_leaves_one_entry_for_that_wake() {
    type Bend = fn(&mut Ports);
    let none: Bend = |_| {};
    let rows: [(&str, Bend); 5] = [
        ("destination", |ports| {
            ports.destination = Arc::new(Down(ports.clone()))
        }),
        ("compute", |ports| {
            ports.compute = Arc::new(Down(ports.clone()))
        }),
        ("blob store", |ports| {
            ports.blob_store = Arc::new(Down(ports.clone()))
        }),
        ("runner", none),
        ("record store", none),
    ];
    for (port, bend) in rows {
        let mut world = World::over(Under::Model, 0, vec![], bend);
        let (task, clock) = (world.task, world.rig.worker_store());
        let earlier = world.rig.kernel.claim(task).unwrap();
        let id = world.rig.kernel.request_effect(&earlier, intent(tracker()));
        let id = id.unwrap();
        world.rig.destination.fail_next(PortErrorKind::Unavailable);
        let sent = world.rig.kernel.dispatch(&earlier, id);
        assert_eq!(sent, Err(KernelError::Unavailable));
        let input = ToolRequest::new(vec![COMMAND_V1]);
        let job = world.rig.kernel.run_tool(&earlier, input).unwrap();
        let compute = world.rig.ports.compute();
        compute.release(compute.live()[0].1.instance).unwrap();
        let named = match port {
            "destination" => Some(Key::Operation(id)),
            "compute" => Some(Key::Wait(job)),
            _ => None,
        };
        let inputs: Vec<Key> = [Key::Task(task)].into_iter().chain(named).collect();
        for wake in 1..=2 {
            clock.advance(2 * LEASE_TERM_MS);
            assert_eq!(world.did(), PassKind::Claimed, "{port}");
            let held = world.rig.task(task).0;
            let fault = PortErrorKind::Unavailable;
            match port {
                "runner" => world
                    .runner
                    .inner
                    .fail_next(FailedCall::SubmitDropped, fault),
                "record store" => {
                    let (entry, store) = (IndexEntry::OperationTask(task), &world.store);
                    store.fail_read_of(entry, fault);
                    store.fail_get_of(Key::Task(task), fault);
                }
                _ => {}
            }
            let did = world.did();
            assert_eq!(did, PassKind::Ended(EndCause::NotStarted), "{port}");
            assert_eq!(world.rig.task(task).0, held, "{port}: the grants stand");
            let stood = decisions(world.rig.observer());
            let stored = if port == "record store" { 0 } else { wake };
            assert_eq!(stood.len(), stored, "{port}: one entry for each wake");
            for entry in &stood {
                world.holds(
                    entry,
                    "wake",
                    Some((FaultClass::Unavailable, "unavailable")),
                );
                assert_eq!(entry.inputs, inputs, "{port}");
            }
        }
    }
}

/// A denied read, malformed requests, another task's wait, a busy store and the deadline are no decisions.
#[test]
fn what_is_no_decision_of_the_host_leaves_no_entry() {
    use RunRefusal::{Busy, Denied, Invalid, WrongTask};
    let at = Timestamp::from_millis(START);
    let absent = EventId::mint(at, 0xab).unwrap();
    let foreign = wait_on(CorrelationId::mint(at, 0xac).unwrap(), START + 900_000);
    let unheld = Step::new(vec![absent], vec![], vec![], StepEnd::Continue);
    let asks = vec![
        RunRequest::Read(Key::Event(absent)),
        RunRequest::CommitStep(unheld),
        RunRequest::RunTool(ToolRequest::new(vec![])),
        RunRequest::RegisterWait(foreign.clone()),
        effect(),
    ];
    let mut world = World::started(Under::Model, 0, asks);
    let other = world.rig.leased_task("other");
    world.rig.kernel.register_wait(&other, foreign).unwrap();
    for wire in [Denied, Invalid, Invalid, WrongTask, Busy] {
        if wire == Busy {
            world.contend();
        }
        let (reply, stood) = world.answered();
        assert_eq!(reply, RunReply::Refused(wire));
        assert_eq!(stood, [], "{wire:?}");
    }
    world.rig.worker_store().advance(600_000);
    assert_eq!(world.did(), PassKind::Ended(EndCause::Deadline));
    assert_eq!(decisions(world.rig.observer()), [], "the deadline");
}
