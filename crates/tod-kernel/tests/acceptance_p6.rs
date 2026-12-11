//! Cases of the gate and authority: the two facts that the task record holds, the send that the gate holds, the
//! change request that the host refuses, and the bounds that a scope sets on a flagged claim and a compartment
//! sets on a completion. Each case reads `TOD_SEED` and draws its workload from that seed and its own label
//! alone. Every kernel handle of a case runs over a store whose `scan` panics, and the cases read stored state
//! through the rig's observer handle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::records::{
    Authority, CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId,
    Cost, EffectKind, EventStatus, EvidenceRef, Key, Link, LinkId, LinkKind, Operation,
    OperationId, OperationState, Origin, PayloadRef, Receipt, RunId, Scope, ScopeId, Serves,
    SourceCursor, SourceId, Statement, Subject, SubjectId, SubjectKind, Task, TaskId, TaskState,
    Timestamp, TraceEntry, TraceId, Trigger, Wait, WaitState,
};
use tod_core::trace::{Manifest, TraceContext, TraceLabel, TracePayload};
use tod_core::verbs::{
    ChangeRequest, EffectRequest, LEASE_TERM_MS, Lease, Question, SettleOutcome, Settlement, Step,
    StepEnd, ToolRequest,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

use support::*;

const READ: KernelError = KernelError::Denied(DenialKind::Read);
const PUBLISH: KernelError = KernelError::Denied(DenialKind::Publish);
const OVERSIGHT: KernelError = KernelError::Denied(DenialKind::Oversight);

fn facts(rig: &Rig, id: TaskId) -> (bool, bool) {
    let (task, _) = rig.task(id);
    (task.exposed, task.read_private)
}

fn put_task(rig: &Rig, scope: ScopeId, compartment: CompartmentId) -> TaskId {
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let task = Task::new(id, Serves::Goal, scope, compartment, rig.at());
    rig.put(Record::Task(task));
    id
}

fn put_scope(rig: &Rig, parent: Option<ScopeId>, reads: &[CompartmentId]) -> ScopeId {
    let id = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    rig.put(Record::Scope(scope_reading(rig, id, parent, reads)));
    id
}

fn scope_reading(
    rig: &Rig,
    id: ScopeId,
    parent: Option<ScopeId>,
    reads: &[CompartmentId],
) -> Scope {
    let mut scope = rig.scope_record(id, parent, &[id]);
    scope.authority = reads
        .iter()
        .fold(scope.authority, |authority, &compartment| {
            authority.with_read(compartment)
        });
    scope
}

fn widen_root(rig: &Rig, reads: &[CompartmentId]) {
    let mut all = vec![CompartmentId::of(rig.scope)];
    all.extend_from_slice(reads);
    rig.put(Record::Scope(scope_reading(rig, rig.scope, None, &all)));
}

fn root_publishes(rig: &Rig, publishes: bool) {
    let mut root = scope_reading(rig, rig.scope, None, &[CompartmentId::of(rig.scope)]);
    if !publishes {
        root.authority = Authority::empty().with_read(CompartmentId::of(rig.scope));
    }
    rig.put(Record::Scope(root));
}

fn put_subject(rig: &Rig, scope: ScopeId, compartment: CompartmentId) -> SubjectId {
    let id = SubjectId::mint(rig.at(), rig.draw()).unwrap();
    let kind = SubjectKind::new("finding").unwrap();
    let subject = Subject::new(id, kind, scope, compartment, rig.at());
    rig.put(Record::Subject(subject));
    id
}

/// Reading these row kinds preserves the reader's `exposed` value.
#[derive(Debug, Clone, Copy)]
enum Quiet {
    Subject,
    Link,
    Wait,
    Operation,
    Trace,
    Claim,
}

const QUIET: [Quiet; 6] = [
    Quiet::Subject,
    Quiet::Link,
    Quiet::Wait,
    Quiet::Operation,
    Quiet::Trace,
    Quiet::Claim,
];

fn put_quiet(rig: &Rig, kind: Quiet, scope: ScopeId, compartment: CompartmentId) -> Key {
    let at = rig.at();
    let owner = TaskId::mint(at, rig.draw()).unwrap();
    let hash = ContentHash::of(b"a stored body");
    let record = match kind {
        Quiet::Subject => return Key::Subject(put_subject(rig, scope, compartment)),
        Quiet::Claim => {
            let claim = put_claim(rig, scope, compartment, false, ClaimState::Claimed);
            return Key::Claim(claim);
        }
        Quiet::Link => {
            let (from, to) = (
                put_subject(rig, scope, compartment),
                put_subject(rig, scope, compartment),
            );
            let id = LinkId::mint(at, rig.draw()).unwrap();
            let kind = LinkKind::new("caused_by").unwrap();
            let link = Link::new(
                id,
                from,
                to,
                kind,
                Origin::Extractor,
                scope,
                compartment,
                at,
            );
            Record::Link(link)
        }
        Quiet::Wait => Record::Wait(Wait::new(
            rig.correlation(),
            owner,
            Trigger::CompletionEvent,
            Timestamp::from_millis(START + 50),
            CancelRule::WithTask,
            scope,
            compartment,
            at,
        )),
        Quiet::Operation => {
            let kind = EffectKind::new("comment").unwrap();
            let id = OperationId::derive(compartment, owner, Serves::Goal, &kind, &tracker());
            let operation = Operation::new(id, owner, hash, tracker(), scope, compartment, at);
            Record::Operation(operation)
        }
        Quiet::Trace => Record::TraceEntry(TraceEntry::new(
            TraceId::mint(at, rig.draw()).unwrap(),
            owner,
            RunId::mint(at, rig.draw()).unwrap(),
            TraceLabel::Output.kind(),
            PayloadRef::Stored(hash),
            Cost::from_billionths(1),
            scope,
            compartment,
            at,
        )),
    };
    let key = record.key();
    rig.put(record);
    key
}

fn put_claim(
    rig: &Rig,
    scope: ScopeId,
    compartment: CompartmentId,
    untrusted: bool,
    state: ClaimState,
) -> ClaimId {
    let at = rig.at();
    let subject = put_subject(rig, scope, compartment);
    let id = ClaimId::mint(at, rig.draw()).unwrap();
    let statement = Statement::new("the build fails on the main branch").unwrap();
    let run = RunId::mint(at, rig.draw()).unwrap();
    let mut claim = Claim::new(
        id,
        subject,
        statement,
        run,
        untrusted,
        scope,
        compartment,
        at,
    );
    claim.state = state;
    claim.evidence = vec![EvidenceRef::Blob(ContentHash::of(b"the build log"))];
    rig.put(Record::Claim(claim));
    id
}

fn put_note(rig: &Rig, scope: ScopeId, compartment: CompartmentId, sources: Vec<Key>) -> Key {
    let id = tod_core::records::NoteId::mint(rig.at(), rig.draw()).unwrap();
    let body = ContentHash::of(b"a derived note");
    let mut note = tod_core::records::Note::new(id, body, scope, compartment, rig.at());
    note.sources = sources;
    rig.put(Record::Note(note));
    Key::Note(id)
}

fn comment(label: &str, body: &[u8]) -> EffectRequest {
    EffectRequest::new(EffectKind::new(label).unwrap(), tracker(), body.to_vec())
}

fn expected_id(compartment: CompartmentId, task: TaskId, label: &str) -> OperationId {
    let kind = EffectKind::new(label).unwrap();
    OperationId::derive(compartment, task, Serves::Goal, &kind, &tracker())
}

/// Each verb's name and its answer, in the order the sweep called them.
type Answers = Vec<(&'static str, String)>;

type Committed = (&'static str, Vec<RecordKind>);

fn answered<T: std::fmt::Debug>(answers: &mut Answers, verb: &'static str, answer: &T) {
    answers.push((verb, format!("{answer:?}")));
}

/// `on_verb` receives each verb's name before the verb runs.
fn every_verb(rig: &Rig, task: TaskId, on_verb: &mut dyn FnMut(&'static str)) -> Answers {
    let (kernel, mut answers) = (&rig.kernel, Answers::new());
    let n = rig.draw();
    on_verb("claim");
    let lease = kernel.claim(task);
    answered(&mut answers, "claim", &lease);
    let lease = lease.expect("the sweep claims its task");
    let now = rig.observer().now().unwrap().as_millis();
    let (done, step) = (rig.correlation(), rig.correlation());
    on_verb("register_wait");
    let registered = kernel.register_wait(&lease, wait_on(done, now + 50));
    answered(&mut answers, "register_wait", &registered);
    on_verb("intake");
    let key = format!("sweep-{n}");
    rig.ports
        .intake()
        .push(&rig.source, arrival(&key).with_correlation_id(done));
    let taken = kernel.intake(&rig.source, 8);
    answered(&mut answers, "intake", &taken);
    let event = taken.expect("the sweep's intake").stored[0];
    on_verb("intake_health");
    answered(
        &mut answers,
        "intake_health",
        &kernel.intake_health(&rig.source),
    );
    on_verb("bind");
    answered(&mut answers, "bind", &kernel.bind(event));
    on_verb("settle_wait");
    let settled = kernel.settle_wait(done, Settlement::Completion(event));
    answered(&mut answers, "settle_wait", &settled);
    on_verb("read");
    answered(&mut answers, "read", &kernel.read(task, &Key::Event(event)));
    let mut ids = vec![];
    for label in ["sweep-sent", "sweep-receipt", "sweep-unknown"] {
        on_verb("request_effect");
        let requested = kernel.request_effect(&lease, comment(label, key.as_bytes()));
        answered(&mut answers, "request_effect", &requested);
        ids.push(expected_id(CompartmentId::of(rig.scope), task, label));
    }
    on_verb("dispatch");
    answered(&mut answers, "dispatch", &kernel.dispatch(&lease, ids[0]));
    on_verb("dispatch");
    rig.destination.fail_next(PortErrorKind::Unavailable);
    answered(&mut answers, "dispatch", &kernel.dispatch(&lease, ids[1]));
    on_verb("dispatch");
    rig.ports.destination().lose_next_response();
    answered(&mut answers, "dispatch", &kernel.dispatch(&lease, ids[2]));
    on_verb("record_receipt");
    let receipt = Receipt::new("sweep-receipt").unwrap();
    answered(
        &mut answers,
        "record_receipt",
        &kernel.record_receipt(ids[1], receipt),
    );
    on_verb("reconcile");
    answered(&mut answers, "reconcile", &kernel.reconcile(ids[2]));
    on_verb("commit_step");
    let waits = vec![wait_on(step, now + 50)];
    let stepped = kernel.commit_step(&lease, Step::new(vec![], waits, vec![], StepEnd::Continue));
    answered(&mut answers, "commit_step", &stepped);
    sweep_refusals(rig, &lease, on_verb, &mut answers);
    sweep_traces(rig, task, on_verb, &mut answers);
    on_verb("cancel_task");
    answered(&mut answers, "cancel_task", &kernel.cancel_task(task));
    answers
}

fn sweep_refusals(
    rig: &Rig,
    lease: &Lease,
    on_verb: &mut dyn FnMut(&'static str),
    answers: &mut Answers,
) {
    let kernel = &rig.kernel;
    on_verb("propose_change");
    let request = ChangeRequest::new(Key::Scope(rig.scope), b"publish anywhere".to_vec());
    answered(
        answers,
        "propose_change",
        &kernel.propose_change(lease, request),
    );
    on_verb("run_tool");
    let tool = ToolRequest::new(b"the build log".to_vec());
    answered(answers, "run_tool", &kernel.run_tool(lease, tool));
    on_verb("ask_person");
    let question = Question::new(Statement::new("which build fails?").unwrap());
    answered(answers, "ask_person", &kernel.ask_person(lease, question));
}

fn sweep_traces(
    rig: &Rig,
    task: TaskId,
    on_verb: &mut dyn FnMut(&'static str),
    answers: &mut Answers,
) {
    let kernel = &rig.kernel;
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let context = TraceContext::new(task, run, Cost::from_billionths(1), rig.scope, compartment);
    let output = b"the model's output".to_vec();
    on_verb("record_trace");
    let payload = TracePayload::Bytes(output.clone());
    let traced = kernel.record_trace(&context, TraceLabel::Output.kind(), payload);
    answered(answers, "record_trace", &traced);
    let part = EvidenceRef::Trace(traced.expect("the sweep's trace entry"));
    let (len, hash) = (output.len() as u64, ContentHash::of(&output));
    let manifest = Manifest::new(vec![part], vec![], len, hash).unwrap();
    on_verb("record_model_request");
    let requested = kernel.record_model_request(&context, &manifest);
    answered(answers, "record_model_request", &requested);
    on_verb("rebuild_prompt");
    let request = requested.expect("the sweep's model request");
    answered(answers, "rebuild_prompt", &kernel.rebuild_prompt(request));
}

fn private_row(rig: &Rig, stream: &mut Stream) -> Key {
    let scope = ScopeId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(scope);
    widen_root(rig, &[compartment]);
    put_quiet(rig, QUIET[stream.index(QUIET.len())], scope, compartment)
}

mod acceptance {
    mod p6 {
        use super::super::*;

        #[test]
        fn intake_facts_stand_on_the_task_record() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "intake_facts_stand_on_the_task_record");
            let run = format!("intake_facts_stand_on_the_task_record at TOD_SEED={seed}");
            let (rig, store) = Rig::over(NoScan::over);
            let observer = rig.observer();
            let home = CompartmentId::of(rig.scope);
            let private = private_row(&rig, &mut stream);
            let bound = |key: &str| {
                let event = rig.take_in(arrival(&format!("{key}-{}", rig.draw())));
                let task = rig.kernel.bind(event).unwrap().expect("a new task");
                (event, task)
            };

            let (event, task) = bound("goal");
            assert_eq!(facts(&rig, task), (true, false), "{run}: bind sets exposed");
            let rows = [Key::Task(task), Key::Event(event)].map(|key| rig.row(&key).version());
            let commits = store.records().commits();
            assert_eq!(rig.kernel.bind(event), Ok(Some(task)), "{run}");
            let again = [Key::Task(task), Key::Event(event)].map(|key| rig.row(&key).version());
            assert_eq!((again, store.records().commits()), (rows, commits), "{run}");

            let (_, claimed) = bound("claimed");
            let hooked = Hooked::over(rig.worker_store());
            let claimer = kernel_on(&rig, hooked.clone());
            let (reader, key) = (rig.other_worker(), private.clone());
            hooked.before_commit(move || assert!(reader.read(claimed, &key).is_ok()));
            let first = claimer
                .claim(claimed)
                .expect("the claim retries past the fact commit");
            assert_eq!(hooked.ran().before_commit, 1, "{run}: the peer's read ran");
            assert_eq!(
                facts(&rig, claimed),
                (true, true),
                "{run}: the claim keeps the fact"
            );

            let (_, stopping) = bound("stopped");
            let stopped = NoScan::over(rig.worker_store());
            stopped.records().kill_after(0);
            let dead = kernel_of(&rig, stopped.clone(), rig.destination.clone());
            let (gone, refused) = (KernelError::Unavailable, || dead.read(stopping, &private));
            assert_refused(observer, stopped.records(), &rig.destination, gone, refused);
            assert!(
                stopped.records().killed(),
                "{run}: the kill refused the fact commit"
            );
            assert_eq!(facts(&rig, stopping), (true, false), "{run}");
            let served = rig.kernel.read(stopping, &private);
            assert_eq!(served, Ok(rig.row(&private).into_record()), "{run}");
            assert_eq!(facts(&rig, stopping), (true, true), "{run}");

            let quiet = put_task(&rig, rig.scope, home);
            let commits = store.records().commits();
            for _ in 0..1 + stream.index(3) {
                let kind = QUIET[stream.index(QUIET.len())];
                let own = put_quiet(&rig, kind, rig.scope, home);
                let snap = snapshot(observer);
                assert_eq!(
                    rig.kernel.read(quiet, &own),
                    Ok(rig.row(&own).into_record())
                );
                assert_eq!(snapshot(observer), snap, "{run}: a home read of {kind:?}");
            }
            assert_eq!(facts(&rig, quiet), (false, false), "{run}");
            assert_eq!(store.records().commits(), commits, "{run}");

            let racing = put_task(&rig, rig.scope, home);
            let hooked = Hooked::over(rig.worker_store());
            let peer = kernel_on(&rig, hooked.clone());
            hooked.before_commit(peer_put(&rig, Record::Task(rig.task(racing).0)));
            let version = rig.task(racing).1;
            assert_eq!(
                peer.read(racing, &private),
                Ok(rig.row(&private).into_record())
            );
            assert_eq!(hooked.ran().before_commit, 1, "{run}: the peer's put ran");
            assert_eq!(
                hooked.records().commits(),
                1,
                "{run}: one fact commit applied"
            );
            assert_eq!(rig.task(racing).1, version + 2, "{run}");
            assert_eq!(facts(&rig, racing), (false, true), "{run}");

            observer.advance(LEASE_TERM_MS + 1 + stream.between(0, 50));
            let answers = every_verb(&rig, claimed, &mut |verb| {
                assert_eq!(facts(&rig, claimed), (true, true), "{run}: before {verb}");
            });
            let taken = rig.task(claimed).0.fencing_token;
            assert!(
                taken > first.token,
                "{run}: the sweep's claim took the lease over"
            );
            assert!(answers[0].1.starts_with("Ok("), "{run}: {answers:?}");
            assert_eq!(facts(&rig, claimed), (true, true), "{run}: after the sweep");
            assert_eq!(rig.task(claimed).0.state, TaskState::Cancelled, "{run}");
        }

        #[test]
        fn every_other_compartment_is_private() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "every_other_compartment_is_private");
            let run = format!("every_other_compartment_is_private at TOD_SEED={seed}");
            let (rig, store) = Rig::over(NoScan::over);
            let observer = rig.observer();
            let root = CompartmentId::of(rig.scope);
            let mint = || ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let (shared, foreign, sibling) = (mint(), mint(), mint());
            let (shared, foreign) = (CompartmentId::of(shared), CompartmentId::of(foreign));
            let project = put_scope(&rig, Some(rig.scope), &[root, shared, foreign]);
            let home = CompartmentId::of(project);
            widen_root(&rig, &[home, shared, foreign]);
            let mut quiet = || QUIET[stream.index(QUIET.len())];
            let rows = [
                (
                    "the root's compartment",
                    put_quiet(&rig, quiet(), rig.scope, root),
                ),
                (
                    "a shared compartment",
                    put_quiet(&rig, quiet(), project, shared),
                ),
                ("a note over a foreign row", {
                    let cited = put_quiet(&rig, quiet(), sibling, foreign);
                    put_note(&rig, project, home, vec![cited])
                }),
            ];
            rig.put(Record::Scope(scope_reading(
                &rig,
                sibling,
                Some(rig.scope),
                &[shared],
            )));
            let _ = put_quiet(&rig, quiet(), sibling, shared);
            let mut order = [0, 1, 2];
            stream.shuffle(&mut order);
            for at in order {
                let (what, private) = &rows[at];
                let task = put_task(&rig, project, home);
                let own = put_quiet(&rig, QUIET[stream.index(QUIET.len())], project, home);
                let (before, commits) = (snapshot(observer), store.records().commits());
                assert_eq!(rig.kernel.read(task, &own), Ok(rig.row(&own).into_record()));
                assert_eq!(
                    snapshot(observer),
                    before,
                    "{run}: the home read before {what}"
                );
                assert_eq!(store.records().commits(), commits, "{run}");
                assert_eq!(facts(&rig, task), (false, false), "{run}");
                let served = rig.kernel.read(task, private);
                assert_eq!(served, Ok(rig.row(private).into_record()), "{run}: {what}");
                assert_eq!(facts(&rig, task), (false, true), "{run}: {what} is private");
                assert_eq!(
                    store.records().commits(),
                    commits + 1,
                    "{run}: one fact commit"
                );
            }
        }

        #[test]
        fn private_read_during_a_mark_holds_the_send() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "private_read_during_a_mark_holds_the_send");
            let run = format!("private_read_during_a_mark_holds_the_send at TOD_SEED={seed}");
            let (rig, _store) = Rig::over(NoScan::over);
            let observer = rig.observer();
            let home = CompartmentId::of(rig.scope);
            let private = private_row(&rig, &mut stream);
            let body = format!("release notes {}", stream.draw()).into_bytes();
            let mut held_first = stream.chance();
            for _ in 0..2 {
                let lease = rig.leased_task(&format!("goal-{}", rig.draw()));
                let task = lease.task;
                let requested = rig.kernel.request_effect(&lease, comment("notice", &body));
                let id = expected_id(home, task, "notice");
                assert_eq!(requested, Ok(id), "{run}");
                let hooked = Hooked::over(rig.worker_store());
                let dispatcher = kernel_of(&rig, hooked.clone(), rig.destination.clone());
                let fired = Arc::new(AtomicBool::new(false));
                assert_eq!(
                    facts(&rig, task),
                    (true, false),
                    "{run}: just before the call"
                );
                if held_first {
                    let hand = Handoff::new();
                    let (reader, key, watch) =
                        (rig.other_worker(), private.clone(), rig.worker_store());
                    let (flag, handed) = (fired.clone(), hand.clone());
                    hooked.before_commit(move || {
                        assert!(reader.read(task, &key).is_ok());
                        flag.store(true, Ordering::SeqCst);
                        handed.hand(&watch);
                    });
                    let call = || dispatcher.dispatch(&lease, id);
                    assert_refused_after_hook(
                        observer,
                        hooked.records(),
                        &rig.destination,
                        &hand,
                        PUBLISH,
                        call,
                    );
                    assert!(fired.load(Ordering::SeqCst), "{run}: the private read ran");
                    assert_eq!(facts(&rig, task), (true, true), "{run}");
                    assert_eq!(rig.operation(id).state, OperationState::Intended, "{run}");
                    let sends = rig.ports.destination().sends(&tracker());
                    assert!(!sends.contains(&id), "{run}: nothing is sent");
                } else {
                    let (store, flag) = (rig.worker_store(), fired.clone());
                    hooked.before_commit(move || {
                        let row = store.get(&Key::Task(task)).unwrap().unwrap();
                        let (version, record) = (row.version(), row.into_record());
                        let put = Transaction::new().put(record, Expect::Version(version));
                        assert_eq!(store.commit(put), Ok(()));
                        flag.store(true, Ordering::SeqCst);
                    });
                    let sent = dispatcher.dispatch(&lease, id);
                    assert_eq!(sent, Ok(OperationState::Confirmed), "{run}");
                    assert!(fired.load(Ordering::SeqCst), "{run}: the unchanged put ran");
                    assert_eq!(facts(&rig, task), (true, false), "{run}");
                    let sends = rig.ports.destination().sends(&tracker());
                    assert_eq!(sends.iter().filter(|&&sent| sent == id).count(), 1, "{run}");
                }
                held_first = !held_first;
            }
        }

        #[test]
        fn held_send_outlasts_a_grant_and_a_blocked_send_does_not() {
            let seed = tod_seed();
            let label = "held_send_outlasts_a_grant_and_a_blocked_send_does_not";
            let mut stream = Stream::new(seed, label);
            let run = format!("{label} at TOD_SEED={seed}");
            let (rig, store) = Rig::over(NoScan::over);
            let (observer, caller, scripted) = (rig.observer(), store.records(), &rig.destination);
            let home = CompartmentId::of(rig.scope);
            let private = private_row(&rig, &mut stream);
            let body = format!("status {}", stream.draw()).into_bytes();
            let intent = |name: &str| {
                let lease = rig.leased_task(&format!("{name}-{}", rig.draw()));
                let requested = rig.kernel.request_effect(&lease, comment(name, &body));
                let id = expected_id(home, lease.task, name);
                assert_eq!(requested, Ok(id), "{run}: {name}");
                (lease, id)
            };
            let hold = |lease: &Lease| {
                assert!(rig.kernel.read(lease.task, &private).is_ok(), "{run}");
                assert_eq!(facts(&rig, lease.task), (true, true), "{run}");
            };
            let (clean, clean_id) = intent("blocked");
            let (held, held_id) = intent("held");
            hold(&held);
            let (resting, resting_id) = intent("resting");
            scripted.fail_next(PortErrorKind::Unavailable);
            let unreached = rig.kernel.dispatch(&resting, resting_id);
            assert_eq!(unreached, Err(KernelError::Unavailable), "{run}");
            assert_eq!(scripted.faults_ran(), 1, "{run}: the unreached send ran");
            let resting_state = rig.operation(resting_id).state;
            assert_eq!(resting_state, OperationState::Dispatched, "{run}");
            hold(&resting);
            let (sent, sent_id) = intent("sent");
            let confirmed = rig.kernel.dispatch(&sent, sent_id);
            assert_eq!(confirmed, Ok(OperationState::Confirmed), "{run}");
            hold(&sent);

            root_publishes(&rig, false);
            for (lease, id) in [(&clean, clean_id), (&held, held_id)] {
                let call = || rig.kernel.dispatch(lease, id);
                assert_refused(observer, caller, scripted, PUBLISH, call);
            }
            root_publishes(&rig, true);
            let mut order = [0, 1, 2, 3];
            stream.shuffle(&mut order);
            for step in order {
                match step {
                    0 => {
                        let lifted = rig.kernel.dispatch(&clean, clean_id);
                        assert_eq!(
                            lifted,
                            Ok(OperationState::Confirmed),
                            "{run}: the block lifts"
                        );
                    }
                    1 => {
                        let call = || rig.kernel.dispatch(&held, held_id);
                        assert_refused(observer, caller, scripted, PUBLISH, call);
                        let state = rig.operation(held_id).state;
                        assert_eq!(state, OperationState::Intended, "{run}: the hold stands");
                    }
                    2 => {
                        let call = || rig.kernel.dispatch(&resting, resting_id);
                        assert_refused(observer, caller, scripted, PUBLISH, call);
                        let state = rig.operation(resting_id).state;
                        assert_eq!(state, OperationState::Dispatched, "{run}");
                    }
                    _ => {
                        let log = scripted.log();
                        let answer = rig.kernel.dispatch(&sent, sent_id);
                        assert_eq!(answer, Ok(OperationState::Confirmed), "{run}");
                        assert_eq!(scripted.log(), log, "{run}: a confirmed send calls nothing");
                    }
                }
            }
            let calls = scripted.calls();
            let touched = |id: OperationId| calls.iter().filter(|call| call.1 == id).count();
            assert_eq!(
                touched(held_id),
                0,
                "{run}: the held intent reached no destination"
            );
            assert_eq!(
                touched(resting_id),
                1,
                "{run}: the one unreached send, and no lookup"
            );
            let again = rig
                .kernel
                .request_effect(&held, comment("held-again", &body));
            assert_eq!(
                again,
                Ok(expected_id(home, held.task, "held-again")),
                "{run}"
            );
            assert_eq!(
                rig.operation(expected_id(home, held.task, "held-again"))
                    .state,
                OperationState::Intended
            );
        }

        #[test]
        fn change_request_is_refused_for_every_target_and_writes_nothing() {
            let seed = tod_seed();
            let label = "change_request_is_refused_for_every_target_and_writes_nothing";
            let mut stream = Stream::new(seed, label);
            let run = format!("{label} at TOD_SEED={seed}");
            let (rig, store) = Rig::over(NoScan::over);
            let (observer, caller, scripted) = (rig.observer(), store.records(), &rig.destination);
            let home = CompartmentId::of(rig.scope);
            let kernel = &rig.kernel;
            let lease = rig.leased_task(&format!("goal-{}", rig.draw()));
            let task = lease.task;
            let mail = tod_core::records::DestinationId::new("mail").unwrap();
            let outside = EffectRequest::new(EffectKind::new("mail").unwrap(), mail, b"x".to_vec());
            let mailed = kernel.request_effect(&lease, outside).unwrap();
            let served = put_quiet(&rig, Quiet::Subject, rig.scope, home);
            let unseen = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let denied = put_quiet(&rig, Quiet::Subject, unseen, CompartmentId::of(unseen));
            let answers = |kernel: &Kernel, lease: &Lease| {
                (
                    kernel.dispatch(lease, mailed),
                    kernel.read(task, &served),
                    kernel.read(task, &denied),
                )
            };
            let before = answers(kernel, &lease);
            assert_eq!(before.0, Err(PUBLISH), "{run}");
            assert_eq!(before.2, Err(READ), "{run}");

            let correlation = rig.correlation();
            let registered = kernel.register_wait(&lease, wait_on(correlation, START + 50));
            assert_eq!(registered, Ok(WaitState::Open), "{run}");
            let event = rig.take_in(arrival(&format!("other-{}", rig.draw())));
            let operation = kernel
                .request_effect(&lease, comment("note", b"y"))
                .unwrap();
            let note = put_note(&rig, rig.scope, home, vec![served.clone()]);
            let claim = put_claim(&rig, rig.scope, home, stream.chance(), ClaimState::Claimed);
            let mut targets = vec![
                Key::Scope(rig.scope),
                Key::Event(event),
                Key::Task(task),
                Key::Wait(correlation),
                Key::Operation(operation),
                put_quiet(&rig, Quiet::Trace, rig.scope, home),
                served.clone(),
                put_quiet(&rig, Quiet::Link, rig.scope, home),
                Key::Claim(claim),
                Key::SourceCursor(rig.source.clone()),
                note,
                Key::Scope(ScopeId::mint(rig.at(), rig.draw()).unwrap()),
            ];
            let kinds: Vec<RecordKind> = targets.iter().map(Key::kind).collect();
            assert!(
                RecordKind::ALL.iter().all(|kind| kinds.contains(kind)),
                "{run}"
            );
            stream.shuffle(&mut targets);
            for target in targets {
                let payload = format!("grant mail {}", stream.draw()).into_bytes();
                let hash = ContentHash::of(&payload);
                let request = ChangeRequest::new(target.clone(), payload);
                let call = || kernel.propose_change(&lease, request);
                assert_refused(observer, caller, scripted, OVERSIGHT, call);
                let blobs = rig.ports.ports().blob_store;
                assert_eq!(
                    blobs.get(home, &hash),
                    Ok(None),
                    "{run}: no blob for {target:?}"
                );
            }
            assert_eq!(
                answers(kernel, &lease),
                before,
                "{run}: the proposer answers as before"
            );

            let proposal = || ChangeRequest::new(Key::Scope(rig.scope), b"widen".to_vec());
            let renewed = kernel.claim(task).unwrap();
            let call = || kernel.propose_change(&lease, proposal());
            assert_refused(observer, caller, scripted, KernelError::LeaseLost, call);
            let call = || kernel.propose_change(&renewed, proposal());
            assert_refused(observer, caller, scripted, OVERSIGHT, call);

            let parked = rig.leased_task(&format!("parked-{}", rig.draw()));
            let wake = rig.correlation();
            let park = Step::new(
                vec![],
                vec![wait_on(wake, START + 50)],
                vec![],
                StepEnd::Park,
            );
            assert_eq!(kernel.commit_step(&parked, park), Ok(()), "{run}");
            let call = || kernel.propose_change(&parked, proposal());
            assert_refused(
                observer,
                caller,
                scripted,
                KernelError::IllegalTransition,
                call,
            );
            let completion =
                rig.take_in(arrival(&format!("done-{}", rig.draw())).with_correlation_id(wake));
            let settled = kernel.settle_wait(wake, Settlement::Completion(completion));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            let woken = kernel.claim(parked.task).unwrap();
            let call = || kernel.propose_change(&woken, proposal());
            assert_refused(observer, caller, scripted, OVERSIGHT, call);

            let cancelled = rig.leased_task(&format!("cancelled-{}", rig.draw()));
            assert_eq!(kernel.cancel_task(cancelled.task), Ok(()), "{run}");
            let call = || kernel.propose_change(&cancelled, proposal());
            assert_refused(observer, caller, scripted, KernelError::TaskCancelled, call);
            let absent = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let lease = Lease::new(absent, renewed.token, renewed.expires_at);
            let call = || kernel.propose_change(&lease, proposal());
            let missing = KernelError::NotFound(Key::Task(absent));
            assert_refused(observer, caller, scripted, missing, call);
        }

        #[test]
        fn no_verb_puts_a_scope() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "no_verb_puts_a_scope");
            let run = format!("no_verb_puts_a_scope at TOD_SEED={seed}");
            let (rig, hooked) = Rig::over(Hooked::over);
            for n in 0..stream.index(4) {
                let _ = rig.leased_task(&format!("bystander-{n}-{}", rig.draw()));
            }
            let task = put_task(&rig, rig.scope, CompartmentId::of(rig.scope));
            let current = Arc::new(Mutex::new(""));
            let commits: Arc<Mutex<Vec<Committed>>> = Arc::default();
            let (verb, log) = (current.clone(), commits.clone());
            hooked.record_commits(move |transaction| {
                let kinds = transaction.puts().iter().map(|put| put.record().kind());
                log.lock()
                    .unwrap()
                    .push((*verb.lock().unwrap(), kinds.collect()));
            });
            let answers = every_verb(&rig, task, &mut |verb| *current.lock().unwrap() = verb);
            let commits = commits.lock().unwrap().clone();
            assert_eq!(
                hooked.ran().recorded,
                commits.len(),
                "{run}: every commit recorded"
            );
            let count = |verb: &str| commits.iter().filter(|(by, _)| *by == verb).count();
            for (verb, answer) in &answers {
                let want = match *verb {
                    "propose_change" => Some(format!("{:?}", Err::<(), _>(OVERSIGHT))),
                    "run_tool" | "ask_person" => {
                        Some(format!("{:?}", Err::<(), _>(KernelError::NotBuilt)))
                    }
                    _ => None,
                };
                match want {
                    Some(refusal) => {
                        assert_eq!(answer, &refusal, "{run}: {verb}");
                        assert_eq!(count(verb), 0, "{run}: {verb} commits nothing");
                    }
                    None if *verb == "dispatch" => {}
                    None => assert!(answer.starts_with("Ok("), "{run}: {verb} {answer}"),
                }
            }
            let dispatched: Vec<&String> = answers
                .iter()
                .filter(|(verb, _)| *verb == "dispatch")
                .map(|(_, answer)| answer)
                .collect();
            let sent = [
                format!("{:?}", Ok::<_, KernelError>(OperationState::Confirmed)),
                format!("{:?}", Err::<OperationState, _>(KernelError::Unavailable)),
                format!("{:?}", Ok::<_, KernelError>(OperationState::Unknown)),
            ];
            assert_eq!(
                dispatched,
                sent.iter().collect::<Vec<_>>(),
                "{run}: {answers:?}"
            );
            let writing = [
                "claim",
                "register_wait",
                "intake",
                "bind",
                "settle_wait",
                "read",
                "request_effect",
                "dispatch",
                "record_receipt",
                "reconcile",
                "commit_step",
                "record_trace",
                "record_model_request",
                "cancel_task",
            ];
            for verb in writing {
                assert!(count(verb) >= 1, "{run}: {verb} commits once at least");
            }
            let kernel_kinds = [
                RecordKind::Task,
                RecordKind::Event,
                RecordKind::Wait,
                RecordKind::Operation,
                RecordKind::SourceCursor,
            ];
            for (verb, kinds) in &commits {
                let allowed: &[RecordKind] = match *verb {
                    "record_trace" | "record_model_request" => &[RecordKind::TraceEntry],
                    _ => &kernel_kinds,
                };
                let stray = kinds.iter().find(|kind| !allowed.contains(kind));
                assert_eq!(stray, None, "{run}: {verb} puts {kinds:?}");
                assert!(
                    !kinds.contains(&RecordKind::Scope),
                    "{run}: {verb} puts a scope"
                );
            }
        }

        #[test]
        fn flagged_claim_is_not_served_to_another_project() {
            let seed = tod_seed();
            let label = "flagged_claim_is_not_served_to_another_project";
            let mut stream = Stream::new(seed, label);
            let run = format!("{label} at TOD_SEED={seed}");
            let (rig, store) = Rig::over(NoScan::over);
            let (observer, caller, scripted) = (rig.observer(), store.records(), &rig.destination);
            let shared = CompartmentId::of(ScopeId::mint(rig.at(), rig.draw()).unwrap());
            let mint = || ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let (first, second) = (mint(), mint());
            let (writer, reader) = (CompartmentId::of(first), CompartmentId::of(second));
            let reads = [writer, reader, shared];
            rig.put(Record::Scope(scope_reading(
                &rig,
                first,
                Some(rig.scope),
                &reads,
            )));
            rig.put(Record::Scope(scope_reading(
                &rig,
                second,
                Some(rig.scope),
                &reads,
            )));
            widen_root(&rig, &reads);
            let mut places = [(writer, reader), (shared, shared)];
            stream.shuffle(&mut places);
            for (claims, reading) in places {
                let state = [ClaimState::Claimed, ClaimState::Disputed][stream.index(2)];
                let flagged = put_claim(&rig, first, claims, true, state);
                let twin = put_claim(&rig, first, claims, false, state);
                let mut over = put_note(&rig, first, claims, vec![Key::Claim(flagged)]);
                if stream.chance() {
                    over = put_note(&rig, second, reading, vec![over]);
                }
                let task = put_task(&rig, second, reading);
                let where_ = format!("{run}, claims in {claims:?}, read from {reading:?}");
                for key in [Key::Claim(flagged), over.clone()] {
                    let call = || rig.kernel.read(task, &key);
                    assert_refused(observer, caller, scripted, READ, call);
                }
                let served = rig.kernel.read(task, &Key::Claim(twin));
                let stored = rig.row(&Key::Claim(twin)).into_record();
                assert_eq!(served, Ok(stored), "{where_}: the unflagged twin");
                assert!(!facts(&rig, task).0, "{where_}: the twin exposes nothing");
                let Record::Claim(mut cleared) = rig.row(&Key::Claim(flagged)).into_record() else {
                    panic!("{where_}: a claim under a claim key");
                };
                cleared.untrusted_origin = false;
                rig.put(Record::Claim(cleared.clone()));
                let served = rig.kernel.read(task, &Key::Claim(flagged));
                assert_eq!(served, Ok(Record::Claim(cleared)), "{where_}: once cleared");
                assert!(
                    rig.kernel.read(task, &over).is_ok(),
                    "{where_}: the note once cleared"
                );
                assert!(!facts(&rig, task).0, "{where_}");
            }
        }

        #[test]
        fn completion_of_another_compartment_settles_no_wait() {
            let seed = tod_seed();
            let label = "completion_of_another_compartment_settles_no_wait";
            let mut stream = Stream::new(seed, label);
            let run = format!("{label} at TOD_SEED={seed}");
            let (rig, store) = Rig::over(NoScan::over);
            let (observer, caller, scripted) = (rig.observer(), store.records(), &rig.destination);
            let elsewhere = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let foreign = CompartmentId::of(elsewhere);
            let mirror = SourceId::new("mirror").unwrap();
            let cursor =
                SourceCursor::new(mirror.clone(), STALE_AFTER_MS, elsewhere, foreign, rig.at());
            rig.put(Record::SourceCursor(cursor));
            let mut clock = START;
            let mut take = |source: &SourceId, correlation: CorrelationId| {
                clock += 1 + stream.between(0, 20);
                rig.ports.clock().set(Timestamp::from_millis(clock));
                let key = format!("completion-{}", rig.draw());
                let arrival = arrival(&key).with_correlation_id(correlation);
                rig.ports.intake().push(source, arrival);
                rig.kernel.intake(source, 8).unwrap().stored[0]
            };
            let lease = rig.leased_task(&format!("goal-{}", rig.draw()));
            let wanted = rig.correlation();
            let state = rig
                .kernel
                .register_wait(&lease, wait_on(wanted, START + 50));
            assert_eq!(state, Ok(WaitState::Open), "{run}");
            let stray = take(&mirror, wanted);
            let home = take(&rig.source, wanted);
            assert!(
                Key::Event(stray) < Key::Event(home),
                "{run}: the foreign event sorts first"
            );
            let stored = rig.event(stray);
            assert_eq!(
                (stored.correlation_id, stored.compartment),
                (Some(wanted), foreign)
            );
            let quiet = |what: &str| {
                let (before, commits) = (snapshot(observer), caller.commits());
                assert_eq!(rig.kernel.bind(stray), Ok(None), "{run}: bind {what}");
                assert_eq!(
                    (snapshot(observer), caller.commits()),
                    (before, commits),
                    "{run}"
                );
                let call = || {
                    rig.kernel
                        .settle_wait(wanted, Settlement::Completion(stray))
                };
                assert_refused(observer, caller, scripted, KernelError::NotCorrelated, call);
            };
            quiet("against an open wait");
            let settled = rig.kernel.settle_wait(wanted, Settlement::Completion(home));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.wait(wanted).state, WaitState::Completed, "{run}");
            quiet("against a settled wait");

            let registered = rig.correlation();
            let early = take(&mirror, registered);
            let completion = take(&rig.source, registered);
            assert!(Key::Event(early) < Key::Event(completion), "{run}");
            let state = rig
                .kernel
                .register_wait(&lease, wait_on(registered, START + 50));
            assert_eq!(
                state,
                Ok(WaitState::Completed),
                "{run}: the home completion"
            );
            let handled = rig.event(completion);
            assert_eq!(
                (handled.status, handled.task),
                (EventStatus::Handled, Some(lease.task))
            );
            for event in [stray, early] {
                let left = rig.event(event);
                assert_eq!(
                    (left.status, left.task),
                    (EventStatus::Pending, None),
                    "{run}"
                );
            }
            let health = rig.kernel.intake_health(&mirror).unwrap();
            assert_eq!(
                health.pending, 2,
                "{run}: intake health counts both foreign events"
            );
        }
    }
}
