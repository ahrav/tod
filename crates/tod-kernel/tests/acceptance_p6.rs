//! Cases of the gate and authority: the two facts that the task record holds, the send that the gate holds, the
//! change request that the host refuses, and the bounds that a scope sets on a flagged claim and a compartment
//! sets on a completion. Each case reads `TOD_SEED` and draws its workload from that seed and its own label
//! alone. Every kernel handle of a case runs over a store whose `scan` panics, and the cases read stored state
//! through the rig's observer handle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::record_store::{
    Expect, InMemoryRecordStore, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::records::{
    Authority, CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash, CorrelationId,
    Cost, DeliveryId, DeliveryKey, EffectKind, Event, EventId, EventKind, EventStatus, EvidenceRef,
    Key, Link, LinkId, LinkKind, Operation, OperationId, OperationState, Origin, PayloadRef,
    Receipt, RunId, Scope, ScopeId, Serves, SourceCursor, SourceId, Statement, Subject, SubjectId,
    SubjectKind, Task, TaskId, TaskState, Timestamp, TraceEntry, TraceId, Trigger, Wait, WaitState,
};
use tod_core::trace::{Manifest, TraceContext, TraceLabel, TracePayload};
use tod_core::verbs::{
    ChangeRequest, EffectRequest, LEASE_TERM_MS, Lease, Question, SettleOutcome, Settlement, Step,
    StepEnd, ToolRequest,
};
use tod_kernel::{DenialKind, KernelError};

mod support;

use support::*;

const READ: KernelError = KernelError::Denied(DenialKind::Read);
const PUBLISH: KernelError = KernelError::Denied(DenialKind::Publish);
const OVERSIGHT: KernelError = KernelError::Denied(DenialKind::Oversight);
const ATTEMPTS: usize = 8;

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
    rig.put(Record::Scope(scope_reading(rig, rig.scope, None, reads)));
}

fn root_publishes(rig: &Rig, publishes: bool) {
    let mut root = scope_reading(rig, rig.scope, None, &[]);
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

fn put_event(
    rig: &Rig,
    scope: ScopeId,
    compartment: CompartmentId,
    bound: Option<TaskId>,
) -> EventId {
    let id = EventId::mint(rig.at(), rig.draw()).unwrap();
    let key = DeliveryKey::new(&format!("fixture-{}", rig.draw())).unwrap();
    let delivery = DeliveryId::new(SourceId::new("fixture").unwrap(), key);
    let (kind, hash) = (
        EventKind::new("build").unwrap(),
        ContentHash::of(b"a delivery"),
    );
    let mut event = Event::new(id, delivery, kind, hash, scope, compartment, rig.at());
    if bound.is_some() {
        event.status = EventStatus::Handled;
        event.task = bound;
    }
    rig.put(Record::Event(event));
    id
}

fn comment(label: &str, body: &[u8]) -> EffectRequest {
    EffectRequest::new(EffectKind::new(label).unwrap(), tracker(), body.to_vec())
}

fn expected_id(compartment: CompartmentId, task: TaskId, label: &str) -> OperationId {
    let kind = EffectKind::new(label).unwrap();
    OperationId::derive(compartment, task, Serves::Goal, &kind, &tracker())
}

/// `Answers` pairs verb names with results in call order and stores successful values as `Debug` text.
type Answers = Vec<(&'static str, Result<String, KernelError>)>;

type Committed = (&'static str, Vec<RecordKind>);

struct Sweep<'a> {
    rig: &'a Rig,
    caller: &'a InMemoryRecordStore,
    rules: std::collections::VecDeque<(&'static str, KernelError)>,
    answers: Answers,
    on_verb: &'a mut dyn FnMut(&'static str),
}

impl Sweep<'_> {
    fn call<T: std::fmt::Debug>(
        &mut self,
        verb: &'static str,
        call: impl FnOnce() -> Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        (self.on_verb)(verb);
        let answer = match self.rules.front() {
            Some((rule, want)) if *rule == verb => {
                let want = want.clone();
                self.rules.pop_front();
                let (observer, destination) = (self.rig.observer(), &*self.rig.destination);
                assert_refused(observer, self.caller, destination, want.clone(), call);
                Err(want)
            }
            _ => call(),
        };
        let kept = answer.as_ref().map(|value| format!("{value:?}"));
        self.answers.push((verb, kept.map_err(Clone::clone)));
        answer
    }
}

fn refusals(answers: &Answers) -> Vec<(&'static str, KernelError)> {
    let refused = answers.iter().filter_map(|(verb, answer)| {
        let error = answer.as_ref().err()?;
        Some((*verb, error.clone()))
    });
    refused.collect()
}

/// `on_verb` receives each verb name before the call. `rules` lists expected refusals in call order.
fn every_verb(
    rig: &Rig,
    task: TaskId,
    caller: &InMemoryRecordStore,
    rules: Vec<(&'static str, KernelError)>,
    on_verb: &mut dyn FnMut(&'static str),
) -> Answers {
    let kernel = &rig.kernel;
    let mut sweep = Sweep {
        rig,
        caller,
        rules: rules.into(),
        answers: Answers::new(),
        on_verb,
    };
    let lease = sweep.call("claim", || kernel.claim(task));
    let lease = lease.expect("the sweep claims its task");
    let now = rig.observer().now().unwrap().as_millis();
    let (done, step) = (rig.correlation(), rig.correlation());
    let _ = sweep.call("register_wait", || {
        kernel.register_wait(&lease, wait_on(done, now + 50))
    });
    let key = format!("sweep-{}", rig.draw());
    let arriving = arrival(&key).with_correlation_id(done);
    rig.ports.intake().push(&rig.source, arriving);
    let taken = sweep.call("intake", || kernel.intake(&rig.source, 8));
    let event = taken.expect("the sweep's intake").stored[0];
    let _ = sweep.call("intake_health", || kernel.intake_health(&rig.source));
    let _ = sweep.call("bind", || kernel.bind(event));
    let completion = Settlement::Completion(event);
    let _ = sweep.call("settle_wait", || kernel.settle_wait(done, completion));
    let _ = sweep.call("read", || kernel.read(task, &Key::Event(event)));
    let labels = ["sweep-sent", "sweep-receipt", "sweep-unknown"];
    let ids = labels.map(|label| expected_id(CompartmentId::of(rig.scope), task, label));
    for label in labels {
        let request = comment(label, key.as_bytes());
        let _ = sweep.call("request_effect", || kernel.request_effect(&lease, request));
    }
    let held = facts(rig, task) == (true, true);
    let _ = sweep.call("dispatch", || kernel.dispatch(&lease, ids[0]));
    if !held {
        rig.destination.fail_next(PortErrorKind::Unavailable);
    }
    let _ = sweep.call("dispatch", || kernel.dispatch(&lease, ids[1]));
    if !held {
        rig.ports.destination().lose_next_response();
    }
    let _ = sweep.call("dispatch", || kernel.dispatch(&lease, ids[2]));
    let receipt = Receipt::new("sweep-receipt").unwrap();
    let _ = sweep.call("record_receipt", || kernel.record_receipt(ids[1], receipt));
    let _ = sweep.call("reconcile", || kernel.reconcile(ids[2]));
    let step = Step::new(
        vec![],
        vec![wait_on(step, now + 50)],
        vec![],
        StepEnd::Continue,
    );
    let _ = sweep.call("commit_step", || kernel.commit_step(&lease, step));
    let request = ChangeRequest::new(Key::Scope(rig.scope), b"publish anywhere".to_vec());
    let _ = sweep.call("propose_change", || kernel.propose_change(&lease, request));
    let tool = ToolRequest::new(b"the build log".to_vec());
    let _ = sweep.call("run_tool", || kernel.run_tool(&lease, tool));
    let question = Question::new(Statement::new("which build fails?").unwrap());
    let _ = sweep.call("ask_person", || kernel.ask_person(&lease, question));
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    let compartment = CompartmentId::of(rig.scope);
    let context = TraceContext::new(task, run, Cost::from_billionths(1), rig.scope, compartment);
    let output = b"the model's output".to_vec();
    let payload = TracePayload::Bytes(output.clone());
    let traced = sweep.call("record_trace", || {
        kernel.record_trace(&context, TraceLabel::Output.kind(), payload)
    });
    let part = EvidenceRef::Trace(traced.expect("the sweep's trace entry"));
    let (len, hash) = (output.len() as u64, ContentHash::of(&output));
    let manifest = Manifest::new(vec![part], vec![], len, hash).unwrap();
    let requested = sweep.call("record_model_request", || {
        kernel.record_model_request(&context, &manifest)
    });
    let request = requested.expect("the sweep's model request");
    let _ = sweep.call("rebuild_prompt", || kernel.rebuild_prompt(request));
    let _ = sweep.call("cancel_task", || kernel.cancel_task(task));
    let unrun: Vec<_> = sweep.rules.iter().collect();
    assert!(
        unrun.is_empty(),
        "the sweep ran every owed refusal: {unrun:?}"
    );
    sweep.answers
}

/// The kernel source defines the expected verb set for the scope sweep.
fn kernel_verbs() -> std::collections::BTreeSet<String> {
    let mut verbs = std::collections::BTreeSet::new();
    let mut dirs = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path);
            let text = text.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            for line in text.lines() {
                let rest = line.strip_prefix("    pub fn ");
                let rest = rest.or_else(|| line.strip_prefix("    pub const fn "));
                if let Some(name) = rest.and_then(|rest| rest.split(['(', '<']).next()) {
                    verbs.insert(name.to_owned());
                }
            }
        }
    }
    verbs.remove("new");
    verbs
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
            let subject = put_subject(&rig, rig.scope, home);
            let key = DeliveryKey::new(&format!("finding-{}", rig.draw())).unwrap();
            let kind = EventKind::new("build").unwrap();
            let finding =
                tod_core::ports::intake::Arrival::new(key, kind, vec![subject], b"a log".to_vec());
            let finder = rig.kernel.bind(rig.take_in(finding)).unwrap();
            let finder = finder.expect("a new task for a finding");
            assert_eq!(rig.task(finder).0.serves, Serves::Finding(subject), "{run}");
            assert_eq!(
                facts(&rig, finder),
                (true, false),
                "{run}: a finding's task"
            );

            let (_, claimed) = bound("claimed");
            let hooked = Hooked::over(rig.worker_store());
            let claimer = kernel_on(&rig, hooked.clone());
            let reader = kernel_of(
                &rig,
                NoScan::over(rig.worker_store()),
                rig.destination.clone(),
            );
            let key = private.clone();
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
            let renewed = claimer
                .claim(claimed)
                .expect("the holder renews its live lease");
            assert!(renewed.token > first.token, "{run}: a renewal");
            assert_eq!(facts(&rig, claimed), (true, true), "{run}: the renewal");

            let (_, raced) = bound("raced");
            let hooked = Hooked::over(rig.worker_store());
            let racing = kernel_on(&rig, hooked.clone());
            let peer = kernel_of(
                &rig,
                NoScan::over(rig.worker_store()),
                rig.destination.clone(),
            );
            let granted = Arc::new(Mutex::new(None));
            let slot = granted.clone();
            hooked.after_get(Key::Task(raced), || {});
            hooked.after_get(Key::Task(raced), move || {
                *slot.lock().unwrap() = Some(peer.claim(raced));
            });
            let served = racing.read(raced, &private);
            assert_eq!(served, Ok(rig.row(&private).into_record()), "{run}");
            assert_eq!(
                hooked.ran().after_get,
                2,
                "{run}: the peer's claim ran after the read's second get of its task row"
            );
            let granted = granted.lock().unwrap().take();
            let lease = granted
                .expect("the peer's claim ran")
                .expect("the peer's claim is granted");
            let (stored, _) = rig.task(raced);
            assert_eq!(
                (stored.state, stored.fencing_token, stored.lease_expires_at),
                (TaskState::Running, lease.token, Some(lease.expires_at)),
                "{run}: the fact commit keeps the claim"
            );
            assert!(stored.lease_holder.is_some(), "{run}");
            assert_eq!(facts(&rig, raced), (true, true), "{run}");
            assert_eq!(hooked.records().commits(), 1, "{run}: one fact commit");

            let (stop_event, stopping) = bound("stopped");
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
            let finishing = rig.kernel.claim(stopping).unwrap();
            let finish = Step::new(vec![stop_event], vec![], vec![], StepEnd::Finish);
            assert_eq!(rig.kernel.commit_step(&finishing, finish), Ok(()), "{run}");
            assert_eq!(rig.task(stopping).0.state, TaskState::Done, "{run}");
            assert_eq!(facts(&rig, stopping), (true, true), "{run}: the finish");

            let home_reader = put_task(&rig, rig.scope, home);
            let commits = store.records().commits();
            let own = [
                Key::Task(home_reader),
                Key::SourceCursor(rig.source.clone()),
            ];
            for own in own {
                let snap = snapshot(observer);
                assert_eq!(
                    rig.kernel.read(home_reader, &own),
                    Ok(rig.row(&own).into_record())
                );
                assert_eq!(snapshot(observer), snap, "{run}: a home read of {own:?}");
            }
            for kind in QUIET {
                let own = put_quiet(&rig, kind, rig.scope, home);
                let snap = snapshot(observer);
                assert_eq!(
                    rig.kernel.read(home_reader, &own),
                    Ok(rig.row(&own).into_record())
                );
                assert_eq!(snapshot(observer), snap, "{run}: a home read of {kind:?}");
            }
            let owner = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let effect = EffectKind::new("comment").unwrap();
            let id = OperationId::derive(home, owner, Serves::Goal, &effect, &tracker());
            let hash = ContentHash::of(b"a stored body");
            let mut receipted =
                Operation::new(id, owner, hash, tracker(), rig.scope, home, rig.at());
            receipted.state = OperationState::Confirmed;
            receipted.receipt = Some(Receipt::new("a destination's receipt").unwrap());
            rig.put(Record::Operation(receipted));
            let mut completed = Wait::new(
                rig.correlation(),
                owner,
                Trigger::CompletionEvent,
                Timestamp::from_millis(START + 50),
                CancelRule::WithTask,
                rig.scope,
                home,
                rig.at(),
            );
            completed.state = WaitState::Completed;
            let completed_key = Key::Wait(completed.correlation_id);
            rig.put(Record::Wait(completed));
            assert_eq!(facts(&rig, claimed), (true, true), "{run}");
            for own in [Key::Task(claimed), Key::Operation(id), completed_key] {
                let snap = snapshot(observer);
                assert_eq!(
                    rig.kernel.read(home_reader, &own),
                    Ok(rig.row(&own).into_record())
                );
                assert_eq!(snapshot(observer), snap, "{run}: a home read of {own:?}");
            }
            assert_eq!(facts(&rig, home_reader), (false, false), "{run}");
            assert_eq!(store.records().commits(), commits, "{run}");

            for conflicts in [1, ATTEMPTS - 1, ATTEMPTS] {
                let task = put_task(&rig, rig.scope, home);
                let version = rig.task(task).1;
                let hooked = Hooked::over(rig.worker_store());
                let peer = kernel_on(&rig, hooked.clone());
                for _ in 0..conflicts {
                    hooked.before_commit(peer_put(&rig, Record::Task(rig.task(task).0)));
                }
                let answer = peer.read(task, &private);
                assert_eq!(
                    hooked.ran().before_commit,
                    conflicts,
                    "{run}: each peer put ran"
                );
                if conflicts == ATTEMPTS {
                    assert_eq!(answer, Err(KernelError::Contended), "{run}");
                    assert_eq!(facts(&rig, task), (false, false), "{run}");
                    assert_eq!(hooked.records().commits(), 0, "{run}");
                } else {
                    assert_eq!(answer, Ok(rig.row(&private).into_record()), "{run}");
                    assert_eq!(facts(&rig, task), (false, true), "{run}");
                    assert_eq!(hooked.records().commits(), 1, "{run}");
                    let moved = version + conflicts as u64 + 1;
                    assert_eq!(rig.task(task).1, moved, "{run}: {conflicts} peer puts");
                    let (before, commits) = (snapshot(observer), hooked.records().commits());
                    let again = peer.read(task, &private);
                    assert_eq!(again, Ok(rig.row(&private).into_record()), "{run}");
                    assert_eq!(
                        (snapshot(observer), hooked.records().commits()),
                        (before, commits),
                        "{run}: a read of a stored fact commits nothing"
                    );
                }
            }

            let plain = put_task(&rig, rig.scope, home);
            let clean = |after: &str| {
                assert_eq!(facts(&rig, plain), (false, false), "{run}: after {after}");
            };
            let lease = rig.kernel.claim(plain).unwrap();
            clean("a claim");
            let sent = expected_id(home, plain, "plain");
            let requested = rig.kernel.request_effect(&lease, comment("plain", b"z"));
            assert_eq!(requested, Ok(sent), "{run}");
            clean("an intent");
            let delivered = rig.kernel.dispatch(&lease, sent);
            assert_eq!(delivered, Ok(OperationState::Confirmed), "{run}");
            clean("a send");
            let wake = rig.correlation();
            let park = Step::new(
                vec![],
                vec![wait_on(wake, START + 50)],
                vec![],
                StepEnd::Park,
            );
            assert_eq!(rig.kernel.commit_step(&lease, park), Ok(()), "{run}");
            clean("a park");
            let done =
                rig.take_in(arrival(&format!("plain-{}", rig.draw())).with_correlation_id(wake));
            let parked = rig.row(&Key::Task(plain));
            assert_eq!(rig.kernel.bind(done), Ok(Some(plain)), "{run}");
            assert_eq!(
                rig.row(&Key::Task(plain)),
                parked,
                "{run}: the bind of a completion leaves the task row"
            );
            clean("the bind of its completion");
            let settled = rig.kernel.settle_wait(wake, Settlement::Completion(done));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.task(plain).0.state, TaskState::Pending, "{run}");
            clean("the wake");
            let lease = rig.kernel.claim(plain).unwrap();
            let finish = Step::new(vec![done], vec![], vec![], StepEnd::Finish);
            assert_eq!(rig.kernel.commit_step(&lease, finish), Ok(()), "{run}");
            assert_eq!(rig.task(plain).0.state, TaskState::Done, "{run}");
            clean("a finish that lists its handled completion");

            let unguarded = put_task(&rig, rig.scope, home);
            let hooked = Hooked::over(rig.worker_store());
            let reader = kernel_on(&rig, hooked.clone());
            for _ in 0..ATTEMPTS {
                let root = peer_put(&rig, rig.row(&Key::Scope(rig.scope)).into_record());
                let walked = peer_put(&rig, rig.row(&private).into_record());
                hooked.before_commit(move || {
                    root();
                    walked();
                });
            }
            let served = reader.read(unguarded, &private);
            assert_eq!(served, Ok(rig.row(&private).into_record()), "{run}");
            assert_eq!(
                hooked.ran().before_commit,
                1,
                "{run}: a peer's put of the scope and of the served row leaves the fact commit applied"
            );
            assert_eq!(facts(&rig, unguarded), (false, true), "{run}");

            let wake = rig.correlation();
            let park = Step::new(
                vec![],
                vec![wait_on(wake, START + 50)],
                vec![],
                StepEnd::Park,
            );
            assert_eq!(rig.kernel.commit_step(&renewed, park), Ok(()), "{run}");
            assert_eq!(rig.task(claimed).0.state, TaskState::Waiting, "{run}");
            assert_eq!(facts(&rig, claimed), (true, true), "{run}: the park");
            let done =
                rig.take_in(arrival(&format!("wake-{}", rig.draw())).with_correlation_id(wake));
            let settled = rig.kernel.settle_wait(wake, Settlement::Completion(done));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.task(claimed).0.state, TaskState::Pending, "{run}");
            assert_eq!(facts(&rig, claimed), (true, true), "{run}: the wake");

            observer.advance(LEASE_TERM_MS + 1 + stream.between(0, 50));
            let mut taken = None;
            let deferred = vec![
                ("dispatch", PUBLISH),
                ("dispatch", PUBLISH),
                ("dispatch", PUBLISH),
                ("record_receipt", KernelError::IllegalTransition),
                ("propose_change", OVERSIGHT),
                ("run_tool", KernelError::NotBuilt),
                ("ask_person", KernelError::NotBuilt),
            ];
            let caller = store.records();
            let answers = every_verb(&rig, claimed, caller, deferred.clone(), &mut |verb| {
                assert_eq!(facts(&rig, claimed), (true, true), "{run}: before {verb}");
                if verb == "register_wait" {
                    taken = Some(rig.task(claimed).0.fencing_token);
                }
            });
            let taken = taken.expect("the sweep registers a wait after its claim");
            assert!(
                taken > renewed.token,
                "{run}: the sweep's claim took the lease over"
            );
            assert_eq!(refusals(&answers), deferred, "{run}: {answers:?}");
            assert_eq!(facts(&rig, claimed), (true, true), "{run}: after the sweep");
            assert_eq!(rig.task(claimed).0.state, TaskState::Cancelled, "{run}");
        }

        #[test]
        fn every_other_compartment_is_private() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, "every_other_compartment_is_private");
            let run = format!("every_other_compartment_is_private at TOD_SEED={seed}");
            let (rig, store) = Rig::over(Hooked::over);
            let applied: Arc<Mutex<Vec<Transaction>>> = Arc::default();
            let log = applied.clone();
            store.record_commits(move |transaction| locked(&log).push(transaction.clone()));
            let observer = rig.observer();
            let root = CompartmentId::of(rig.scope);
            let mint = || ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let (shared_scope, elsewhere, sibling) = (mint(), mint(), mint());
            let (shared, foreign) = (
                CompartmentId::of(shared_scope),
                CompartmentId::of(elsewhere),
            );
            let project = put_scope(&rig, Some(rig.scope), &[root, shared, foreign]);
            let home = CompartmentId::of(project);
            widen_root(&rig, &[home, shared, foreign]);
            rig.put(Record::Scope(scope_reading(&rig, elsewhere, None, &[])));
            let mut draw_kind = || QUIET[stream.index(QUIET.len())];
            let foreign_event = put_event(&rig, elsewhere, foreign, None);
            let other_task = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let home_event = put_event(&rig, project, home, Some(other_task));
            let rows = [
                (
                    "the root's compartment",
                    put_quiet(&rig, draw_kind(), rig.scope, root),
                    (false, true),
                ),
                (
                    "a shared compartment",
                    put_quiet(&rig, draw_kind(), project, shared),
                    (false, true),
                ),
                (
                    "a note over a foreign row",
                    {
                        let cited = put_quiet(&rig, draw_kind(), sibling, foreign);
                        put_note(&rig, project, home, vec![cited])
                    },
                    (false, true),
                ),
                ("a foreign scope row", Key::Scope(elsewhere), (false, true)),
                (
                    "the root scope of the reader's own chain",
                    Key::Scope(rig.scope),
                    (false, true),
                ),
                (
                    "a home note over the root scope",
                    put_note(&rig, project, home, vec![Key::Scope(rig.scope)]),
                    (false, true),
                ),
                ("a foreign event", Key::Event(foreign_event), (true, true)),
                (
                    "a handled home event bound to another task",
                    Key::Event(home_event),
                    (true, false),
                ),
                (
                    "a home note over a home event",
                    put_note(&rig, project, home, vec![Key::Event(home_event)]),
                    (true, false),
                ),
                (
                    "a home note over a home event and a foreign row",
                    {
                        let cited = put_quiet(&rig, draw_kind(), sibling, foreign);
                        put_note(&rig, project, home, vec![Key::Event(home_event), cited])
                    },
                    (true, true),
                ),
                (
                    "a home note over a foreign row and a home event",
                    {
                        let cited = put_quiet(&rig, draw_kind(), sibling, foreign);
                        put_note(&rig, project, home, vec![cited, Key::Event(home_event)])
                    },
                    (true, true),
                ),
                (
                    "a home note over a home note over a foreign row",
                    {
                        let cited = put_quiet(&rig, draw_kind(), sibling, foreign);
                        let inner = put_note(&rig, project, home, vec![cited]);
                        put_note(&rig, project, home, vec![inner])
                    },
                    (false, true),
                ),
                (
                    "a home note over a home note over a home event",
                    {
                        let inner = put_note(&rig, project, home, vec![Key::Event(home_event)]);
                        put_note(&rig, project, home, vec![inner])
                    },
                    (true, false),
                ),
                (
                    "a foreign note with no source",
                    put_note(&rig, sibling, foreign, vec![]),
                    (false, true),
                ),
            ];
            rig.put(Record::Scope(scope_reading(
                &rig,
                sibling,
                Some(rig.scope),
                &[shared],
            )));
            let _ = put_quiet(&rig, draw_kind(), sibling, shared);
            let mut order: Vec<usize> = (0..rows.len()).collect();
            stream.shuffle(&mut order);
            for at in order {
                let (what, private, owed) = &rows[at];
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
                let (mut owing, version) = rig.task(task);
                (owing.exposed, owing.read_private) = *owed;
                let fact_put = Record::Task(owing);
                locked(&applied).clear();
                let served = rig.kernel.read(task, private);
                assert_eq!(served, Ok(rig.row(private).into_record()), "{run}: {what}");
                assert_eq!(facts(&rig, task), *owed, "{run}: the facts {what} owes");
                assert_eq!(
                    store.records().commits(),
                    commits + 1,
                    "{run}: one fact commit"
                );
                assert_eq!(
                    *locked(&applied),
                    vec![Transaction::new().put(fact_put, Expect::Version(version))],
                    "{run}: {what}: the fact commit puts the actor's task alone, with no guard"
                );
                let (stored, commits) = (snapshot(observer), store.records().commits());
                let again = rig.kernel.read(task, private);
                assert_eq!(again, Ok(rig.row(private).into_record()), "{run}: {what}");
                assert_eq!(
                    (snapshot(observer), store.records().commits()),
                    (stored, commits),
                    "{run}: {what} read again commits nothing"
                );
            }

            let task = put_task(&rig, project, home);
            let mut claim = rig.row(&Key::Claim(put_claim(
                &rig,
                project,
                home,
                false,
                ClaimState::Claimed,
            )));
            let Key::TraceEntry(trace) = put_quiet(&rig, Quiet::Trace, elsewhere, foreign) else {
                panic!("{run}: a trace entry under a trace key");
            };
            if let Record::Claim(mut held) = claim.clone().into_record() {
                held.subject = put_subject(&rig, elsewhere, foreign);
                held.evidence = vec![EvidenceRef::Event(foreign_event), EvidenceRef::Trace(trace)];
                rig.put(Record::Claim(held));
                claim = rig.row(&claim.record().key());
            }
            let mut note = rig.row(&put_note(&rig, project, home, vec![]));
            if let Record::Note(mut held) = note.clone().into_record() {
                held.subjects = vec![put_subject(&rig, elsewhere, foreign)];
                rig.put(Record::Note(held));
                note = rig.row(&note.record().key());
            }
            for row in [claim, note] {
                let (before, commits) = (snapshot(observer), store.records().commits());
                let key = row.record().key();
                assert_eq!(rig.kernel.read(task, &key), Ok(row.into_record()), "{run}");
                assert_eq!(
                    snapshot(observer),
                    before,
                    "{run}: {key:?} names a foreign subject"
                );
                assert_eq!(store.records().commits(), commits, "{run}");
            }
            assert_eq!(facts(&rig, task), (false, false), "{run}");
            let mut subjected = rig.event(put_event(&rig, project, home, None));
            subjected.subjects = vec![put_subject(&rig, elsewhere, foreign)];
            rig.put(Record::Event(subjected.clone()));
            let served = rig.kernel.read(task, &Key::Event(subjected.id));
            assert_eq!(served, Ok(Record::Event(subjected)), "{run}");
            assert_eq!(
                facts(&rig, task),
                (true, false),
                "{run}: a home event that names a foreign subject"
            );

            let states = [
                TaskState::Pending,
                TaskState::Running,
                TaskState::Waiting,
                TaskState::Done,
                TaskState::Cancelled,
            ];
            let (what, both, owed) = &rows[6];
            assert_eq!(*owed, (true, true), "{run}: {what} owes both facts");
            for state in states {
                let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
                let mut actor = Task::new(id, Serves::Goal, project, home, rig.at());
                actor.state = state;
                rig.put(Record::Task(actor));
                let commits = store.records().commits();
                let served = rig.kernel.read(id, both);
                let stored = rig.row(both).into_record();
                assert_eq!(served, Ok(stored), "{run}: {what}, {state:?}");
                assert_eq!(facts(&rig, id), *owed, "{run}: a {state:?} reader");
                assert_eq!(store.records().commits(), commits + 1, "{run}");
                assert_eq!(rig.task(id).0.state, state, "{run}");
            }

            let feed = SourceId::new("shared-feed").unwrap();
            let cursor = SourceCursor::new(feed.clone(), STALE_AFTER_MS, project, shared, rig.at());
            rig.put(Record::SourceCursor(cursor));
            let lodged = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let mut lodged_scope = scope_reading(&rig, lodged, None, &[]);
            lodged_scope.compartment = shared;
            rig.put(Record::Scope(lodged_scope));
            let quiet = QUIET.map(|kind| (put_quiet(&rig, kind, project, shared), (false, true)));
            let loud = [
                (
                    Key::Event(put_event(&rig, project, shared, None)),
                    (true, true),
                ),
                (Key::Task(put_task(&rig, project, shared)), (false, true)),
                (Key::SourceCursor(feed), (false, true)),
                (put_note(&rig, project, shared, vec![]), (false, true)),
                (Key::Scope(lodged), (false, true)),
            ];
            for (row, owed) in quiet.into_iter().chain(loud) {
                let task = put_task(&rig, project, home);
                let served = rig.kernel.read(task, &row);
                assert_eq!(served, Ok(rig.row(&row).into_record()), "{run}: {row:?}");
                assert_eq!(
                    facts(&rig, task),
                    owed,
                    "{run}: {row:?} stands in a shared compartment under the reader's scope"
                );
            }
            let neighbor = put_task(&rig, project, home);
            let commits = store.records().commits();
            for kind in QUIET {
                let row = put_quiet(&rig, kind, sibling, home);
                let served = rig.kernel.read(neighbor, &row);
                assert_eq!(served, Ok(rig.row(&row).into_record()), "{run}: {kind:?}");
            }
            assert_eq!(
                (facts(&rig, neighbor), store.records().commits()),
                ((false, false), commits),
                "{run}: rows of another scope in the reader's compartment"
            );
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
            let mut held = stream.chance();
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
                if held {
                    let hand = Handoff::new();
                    let reader = kernel_of(
                        &rig,
                        NoScan::over(rig.worker_store()),
                        rig.destination.clone(),
                    );
                    let (key, watch) = (private.clone(), rig.worker_store());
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
                held = !held;
            }

            let lease = rig.leased_task(&format!("late-{}", rig.draw()));
            let task = lease.task;
            let requested = rig.kernel.request_effect(&lease, comment("notice", &body));
            let id = expected_id(home, task, "notice");
            assert_eq!(requested, Ok(id), "{run}");
            let reader = kernel_of(
                &rig,
                NoScan::over(rig.worker_store()),
                rig.destination.clone(),
            );
            let key = private.clone();
            let mut marked = rig.operation(id);
            marked.state = OperationState::Dispatched;
            let watch = rig.worker_store();
            rig.destination.on_deliver(move || {
                let stored = watch.get(&Key::Operation(id)).unwrap().unwrap();
                let rule = "the mark is stored before the delivery";
                assert_eq!(stored.into_record(), Record::Operation(marked), "{rule}");
                assert!(reader.read(task, &key).is_ok());
            });
            assert_eq!(facts(&rig, task), (true, false), "{run}: before the call");
            let sent = rig.kernel.dispatch(&lease, id);
            assert_eq!(
                sent,
                Ok(OperationState::Confirmed),
                "{run}: a private read after the mark's commit leaves that send"
            );
            assert_eq!(
                rig.destination.hooks_ran(),
                1,
                "{run}: the read ran in the delivery"
            );
            assert_eq!(facts(&rig, task), (true, true), "{run}");
            let stored = rig.operation(id);
            assert_eq!(stored.state, OperationState::Confirmed, "{run}");
            assert!(stored.receipt.is_some(), "{run}: the receipt is stored");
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
            let (raced, raced_id) = intent("raced");
            hold(&raced);

            root_publishes(&rig, false);
            for (lease, id) in [(&clean, clean_id), (&held, held_id)] {
                let call = || rig.kernel.dispatch(lease, id);
                assert_refused(observer, caller, scripted, PUBLISH, call);
            }
            root_publishes(&rig, true);
            let mut order = ["blocked", "held", "resting", "sent"];
            stream.shuffle(&mut order);
            for step in order {
                match step {
                    "blocked" => {
                        let log = scripted.log();
                        let lifted = rig.kernel.dispatch(&clean, clean_id);
                        assert_eq!(
                            lifted,
                            Ok(OperationState::Confirmed),
                            "{run}: the block lifts"
                        );
                        let delivery = Call {
                            handle: "rig",
                            verb: "deliver",
                            operation: clean_id,
                            payload: body.clone(),
                        };
                        let sent = [log, vec![delivery]].concat();
                        assert_eq!(scripted.log(), sent, "{run}: the lifted block sends once");
                        let stored = rig.operation(clean_id);
                        assert_eq!(stored.state, OperationState::Confirmed, "{run}");
                        assert!(stored.receipt.is_some(), "{run}: the receipt is stored");
                    }
                    "held" => {
                        let call = || rig.kernel.dispatch(&held, held_id);
                        assert_refused(observer, caller, scripted, PUBLISH, call);
                        let state = rig.operation(held_id).state;
                        assert_eq!(state, OperationState::Intended, "{run}: the hold stands");
                    }
                    "resting" => {
                        let call = || rig.kernel.dispatch(&resting, resting_id);
                        assert_refused(observer, caller, scripted, PUBLISH, call);
                        let state = rig.operation(resting_id).state;
                        assert_eq!(state, OperationState::Dispatched, "{run}");
                    }
                    "sent" => {
                        let log = scripted.log();
                        let answer = rig.kernel.dispatch(&sent, sent_id);
                        assert_eq!(answer, Ok(OperationState::Confirmed), "{run}");
                        assert_eq!(scripted.log(), log, "{run}: a confirmed send calls nothing");
                    }
                    other => unreachable!("{other}"),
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
            let again = expected_id(home, held.task, "held-again");
            let requested = rig
                .kernel
                .request_effect(&held, comment("held-again", &body));
            assert_eq!(
                requested,
                Ok(again),
                "{run}: the held task's request stays admitted"
            );
            assert_eq!(
                rig.operation(again).state,
                OperationState::Intended,
                "{run}"
            );
            let looked = scripted.calls().len();
            let reconciled = rig.kernel.reconcile(resting_id);
            assert_eq!(reconciled, Ok(OperationState::Dispatched), "{run}");
            let lookup = scripted.calls()[looked..].to_vec();
            assert_eq!(
                lookup,
                vec![("lookup", resting_id, vec![])],
                "{run}: reconcile looks up"
            );
            let receipt = Receipt::new(&format!("receipt-{}", stream.draw())).unwrap();
            let confirmed = rig.kernel.record_receipt(resting_id, receipt.clone());
            assert_eq!(
                confirmed,
                Ok(OperationState::Confirmed),
                "{run}: a receipt confirms it"
            );
            let stored = rig.operation(resting_id);
            assert_eq!(
                (stored.state, stored.receipt),
                (OperationState::Confirmed, Some(receipt)),
                "{run}: the receipt is stored"
            );

            let stepped = expected_id(home, held.task, "held-step");
            let wake = rig.correlation();
            let park = Step::new(
                vec![],
                vec![wait_on(wake, START + 50)],
                vec![comment("held-step", &body)],
                StepEnd::Park,
            );
            assert_eq!(rig.kernel.commit_step(&held, park), Ok(()), "{run}");
            assert_eq!(
                (rig.operation(stepped).state, rig.task(held.task).0.state),
                (OperationState::Intended, TaskState::Waiting),
                "{run}: a held task's step stores its intent and parks"
            );
            let call = || rig.kernel.dispatch(&held, stepped);
            assert_refused(observer, caller, scripted, PUBLISH, call);
            let done =
                rig.take_in(arrival(&format!("wake-{}", rig.draw())).with_correlation_id(wake));
            let settled = rig.kernel.settle_wait(wake, Settlement::Completion(done));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.task(held.task).0.state, TaskState::Pending, "{run}");
            for id in [stepped, held_id] {
                let call = || rig.kernel.dispatch(&held, id);
                assert_refused(observer, caller, scripted, PUBLISH, call);
            }

            let hooked = Hooked::over(rig.worker_store());
            let dispatcher = kernel_of(&rig, hooked.clone(), rig.destination.clone());
            let peer = kernel_of(
                &rig,
                NoScan::over(rig.worker_store()),
                rig.destination.clone(),
            );
            let cancelled = raced.task;
            let (hand, watch) = (Handoff::new(), rig.worker_store());
            let handed = hand.clone();
            hooked.after_get(Key::Task(cancelled), move || {
                assert_eq!(peer.cancel_task(cancelled), Ok(()));
                handed.hand(&watch);
            });
            let call = || dispatcher.dispatch(&raced, raced_id);
            let (records, gone) = (hooked.records(), KernelError::TaskCancelled);
            assert_refused_after_hook(observer, records, scripted, &hand, gone, call);
            assert_eq!(
                hooked.ran().after_get,
                1,
                "{run}: the cancel ran after the mark's read of the held task"
            );
            let state = rig.operation(raced_id).state;
            assert_eq!(state, OperationState::Intended, "{run}");

            let (parker, parked_id) = intent("parked");
            let woken_id = expected_id(home, parker.task, "woken");
            let requested = rig.kernel.request_effect(&parker, comment("woken", &body));
            assert_eq!(requested, Ok(woken_id), "{run}");
            let wake = rig.correlation();
            let park = Step::new(
                vec![],
                vec![wait_on(wake, START + 50)],
                vec![],
                StepEnd::Park,
            );
            assert_eq!(rig.kernel.commit_step(&parker, park), Ok(()), "{run}");
            let state = |task: TaskId| rig.task(task).0.state;
            assert_eq!(state(parker.task), TaskState::Waiting, "{run}");
            let delivered = rig.kernel.dispatch(&parker, parked_id);
            assert_eq!(
                delivered,
                Ok(OperationState::Confirmed),
                "{run}: a parker's lease sends for its Waiting task"
            );
            let done =
                rig.take_in(arrival(&format!("wake-{}", rig.draw())).with_correlation_id(wake));
            let settled = rig.kernel.settle_wait(wake, Settlement::Completion(done));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(state(parker.task), TaskState::Pending, "{run}");
            let delivered = rig.kernel.dispatch(&parker, woken_id);
            assert_eq!(
                delivered,
                Ok(OperationState::Confirmed),
                "{run}: a parker's lease sends for its woken task"
            );

            let (broken, broken_id) = intent("broken");
            let whole = scope_reading(&rig, rig.scope, None, &[]);
            let mint = || ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let (absent, narrow) = (mint(), mint());
            let mut silent = scope_reading(&rig, narrow, None, &[]);
            silent.authority = Authority::empty();
            rig.put(Record::Scope(silent));
            let (mut orphan, mut ring, mut misplaced, mut child) =
                (whole.clone(), whole.clone(), whole.clone(), whole.clone());
            orphan.parent = Some(absent);
            ring.parent = Some(rig.scope);
            misplaced.scope = absent;
            child.parent = Some(narrow);
            let mut chains = [
                ("an absent parent", orphan),
                ("a cycle", ring),
                ("an ill-formed scope", misplaced),
                ("a parent without the destination", child),
            ];
            stream.shuffle(&mut chains);
            for (what, root) in chains {
                rig.put(Record::Scope(root));
                let call = || rig.kernel.dispatch(&broken, broken_id);
                assert_refused(observer, caller, scripted, PUBLISH, call);
                let state = rig.operation(broken_id).state;
                assert_eq!(state, OperationState::Intended, "{run}: {what} blocks");
            }
            rig.put(Record::Scope(whole));
            let lifted = rig.kernel.dispatch(&broken, broken_id);
            assert_eq!(
                lifted,
                Ok(OperationState::Confirmed),
                "{run}: the whole chain lifts the block"
            );

            let owner = rig.leased_task(&format!("forged-{}", rig.draw()));
            let elsewhere = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let foreign = CompartmentId::of(elsewhere);
            let kind = EffectKind::new("forged").unwrap();
            let hash = ContentHash::of(b"bytes of another compartment");
            assert_eq!(facts(&rig, sent.task), (true, true), "{run}");
            for lease in [&owner, &sent] {
                let (task, at) = (lease.task, rig.at());
                let forged = OperationId::derive(foreign, task, Serves::Goal, &kind, &tracker());
                let operation =
                    Operation::new(forged, task, hash, tracker(), rig.scope, foreign, at);
                rig.put(Record::Operation(operation));
                let call = || rig.kernel.dispatch(lease, forged);
                assert_refused(observer, caller, scripted, KernelError::WrongTask, call);
            }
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
            let kind = EffectKind::new("mail").unwrap();
            let mailed = OperationId::derive(home, task, Serves::Goal, &kind, &mail);
            let outside = EffectRequest::new(kind, mail.clone(), b"x".to_vec());
            assert_eq!(kernel.request_effect(&lease, outside), Ok(mailed), "{run}");
            let served = put_quiet(&rig, Quiet::Subject, rig.scope, home);
            let unseen = ScopeId::mint(rig.at(), rig.draw()).unwrap();
            let denied = put_quiet(&rig, Quiet::Subject, unseen, CompartmentId::of(unseen));
            let (served_row, denied_row) = (rig.row(&served), rig.row(&denied));
            let assert_proposer_access = |when: &str| {
                let call = || kernel.dispatch(&lease, mailed);
                assert_refused(observer, caller, scripted, PUBLISH, call);
                let call = || kernel.read(task, &denied);
                assert_refused(observer, caller, scripted, READ, call);
                let read = kernel.read(task, &served);
                assert_eq!(read, Ok(served_row.clone().into_record()), "{run}: {when}");
                assert_eq!(rig.row(&served), served_row, "{run}: {when}");
            };
            assert_eq!(
                facts(&rig, task),
                (true, false),
                "{run}: the proposer holds one fact"
            );
            assert_proposer_access("before the proposals");

            let correlation = rig.correlation();
            let registered = kernel.register_wait(&lease, wait_on(correlation, START + 50));
            assert_eq!(registered, Ok(WaitState::Open), "{run}");
            let event = rig.take_in(arrival(&format!("other-{}", rig.draw())));
            let operation = expected_id(home, task, "note");
            let requested = kernel.request_effect(&lease, comment("note", b"y"));
            assert_eq!(requested, Ok(operation), "{run}");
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
            for payload in [vec![], vec![7; 70_000]] {
                let (hash, len) = (ContentHash::of(&payload), payload.len());
                let request = ChangeRequest::new(Key::Scope(rig.scope), payload);
                let call = || kernel.propose_change(&lease, request);
                assert_refused(observer, caller, scripted, OVERSIGHT, call);
                let blobs = rig.ports.ports().blob_store;
                assert_eq!(blobs.get(home, &hash), Ok(None), "{run}: {len} bytes");
            }
            assert_proposer_access("after the proposals");
            let mut root = scope_reading(&rig, rig.scope, None, &[]);
            root.authority = root.authority.with_publish(mail);
            rig.put(Record::Scope(root.clone()));
            let granted = kernel.dispatch(&lease, mailed);
            assert_eq!(
                granted,
                Ok(OperationState::Confirmed),
                "{run}: the owner's grant lifts the block"
            );
            root.authority = root.authority.with_read(CompartmentId::of(unseen));
            rig.put(Record::Scope(root));
            let read = kernel.read(task, &denied);
            assert_eq!(
                read,
                Ok(denied_row.clone().into_record()),
                "{run}: a grant of its compartment serves the denied subject"
            );
            assert_eq!(rig.row(&denied), denied_row, "{run}");

            let proposal = || ChangeRequest::new(Key::Scope(rig.scope), b"widen".to_vec());
            let renewed = kernel.claim(task).unwrap();
            let call = || kernel.propose_change(&lease, proposal());
            assert_refused(observer, caller, scripted, KernelError::LeaseLost, call);
            let call = || kernel.propose_change(&renewed, proposal());
            assert_refused(observer, caller, scripted, OVERSIGHT, call);
            let second = NoScan::over(rig.worker_store());
            let presenter = kernel_of(&rig, second.clone(), rig.destination.clone());
            let call = || presenter.propose_change(&renewed, proposal());
            assert_refused(observer, second.records(), scripted, OVERSIGHT, call);
            let ahead = renewed.token.successor().expect("a token below the bound");
            let ahead = Lease::new(task, ahead, renewed.expires_at);
            let call = || kernel.propose_change(&ahead, proposal());
            assert_refused(observer, caller, scripted, KernelError::LeaseLost, call);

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
            let initial = tod_core::records::FencingToken::INITIAL;
            let stale = Lease::new(parked.task, initial, parked.expires_at);
            let call = || kernel.propose_change(&stale, proposal());
            assert_refused(observer, caller, scripted, KernelError::LeaseLost, call);
            let stopped = NoScan::over(rig.worker_store());
            stopped.records().kill_after(0);
            let judge = kernel_of(&rig, stopped.clone(), rig.destination.clone());
            let lost = judge.propose_change(&stale, proposal());
            assert_eq!(lost, Err(KernelError::LeaseLost), "{run}");
            assert!(
                !stopped.records().killed(),
                "{run}: a stale proposal makes no commit call"
            );
            let unleased = put_task(&rig, rig.scope, home);
            let unleased = Lease::new(unleased, initial, parked.expires_at);
            let call = || kernel.propose_change(&unleased, proposal());
            assert_refused(observer, caller, scripted, KernelError::NotLeased, call);
            let other = Lease::new(unleased.task, renewed.token, parked.expires_at);
            let call = || kernel.propose_change(&other, proposal());
            assert_refused(observer, caller, scripted, KernelError::LeaseLost, call);
            let half = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let mut row = Task::new(half, Serves::Goal, rig.scope, home, rig.at());
            row.state = TaskState::Running;
            row.lease_holder = tod_core::records::WorkerId::mint(rig.at(), rig.draw());
            assert!(row.lease_holder.is_some() && !row.is_well_formed(), "{run}");
            rig.put(Record::Task(row));
            let half = Lease::new(half, initial, parked.expires_at);
            let call = || kernel.propose_change(&half, proposal());
            assert_refused(observer, caller, scripted, KernelError::NotLeased, call);
            let completion =
                rig.take_in(arrival(&format!("done-{}", rig.draw())).with_correlation_id(wake));
            let settled = kernel.settle_wait(wake, Settlement::Completion(completion));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.task(parked.task).0.state, TaskState::Pending, "{run}");
            let call = || kernel.propose_change(&parked, proposal());
            assert_refused(
                observer,
                caller,
                scripted,
                KernelError::IllegalTransition,
                call,
            );
            let woken = kernel.claim(parked.task).unwrap();
            let call = || kernel.propose_change(&woken, proposal());
            assert_refused(observer, caller, scripted, OVERSIGHT, call);

            let finished = rig.leased_task(&format!("finished-{}", rig.draw()));
            let finish = Step::new(vec![], vec![], vec![], StepEnd::Finish);
            assert_eq!(kernel.commit_step(&finished, finish), Ok(()), "{run}");
            assert_eq!(rig.task(finished.task).0.state, TaskState::Done, "{run}");
            let call = || kernel.propose_change(&finished, proposal());
            assert_refused(
                observer,
                caller,
                scripted,
                KernelError::IllegalTransition,
                call,
            );

            let cancelled = rig.leased_task(&format!("cancelled-{}", rig.draw()));
            assert_eq!(kernel.cancel_task(cancelled.task), Ok(()), "{run}");
            let call = || kernel.propose_change(&cancelled, proposal());
            assert_refused(observer, caller, scripted, KernelError::TaskCancelled, call);
            let absent = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let lease = Lease::new(absent, renewed.token, renewed.expires_at);
            let call = || kernel.propose_change(&lease, proposal());
            let missing = KernelError::NotFound(Key::Task(absent));
            assert_refused(observer, caller, scripted, missing, call);

            observer.advance(LEASE_TERM_MS + 1 + stream.between(0, 50));
            assert!(
                observer.now().unwrap() > woken.expires_at,
                "{run}: the lease's term ended and no claim replaced it"
            );
            let call = || kernel.propose_change(&woken, proposal());
            assert_refused(observer, caller, scripted, OVERSIGHT, call);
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
            let applied = hooked.records().commits();
            let mut held_before: Vec<(&'static str, (bool, bool))> = vec![];
            let rules = vec![
                ("propose_change", OVERSIGHT),
                ("run_tool", KernelError::NotBuilt),
                ("ask_person", KernelError::NotBuilt),
            ];
            let answers = every_verb(&rig, task, hooked.records(), rules, &mut |verb| {
                *current.lock().unwrap() = verb;
                held_before.push((verb, facts(&rig, task)));
            });
            let read_at = held_before.iter().position(|(verb, _)| *verb == "read");
            let read_at = read_at.expect("the sweep reads its event");
            for (at, (verb, held)) in held_before.iter().enumerate() {
                let owed = (at > read_at, false);
                assert_eq!(*held, owed, "{run}: the facts before {verb}, call {at}");
            }
            assert_eq!(facts(&rig, task), (true, false), "{run}: after the sweep");
            let commits = commits.lock().unwrap().clone();
            assert_eq!(
                hooked.records().commits() - applied,
                commits.len() as u64,
                "{run}: the record holds every applied commit of the sweep"
            );
            let count = |verb: &str| commits.iter().filter(|(by, _)| *by == verb).count();
            let refused = vec![
                ("dispatch", KernelError::Unavailable),
                ("propose_change", OVERSIGHT),
                ("run_tool", KernelError::NotBuilt),
                ("ask_person", KernelError::NotBuilt),
            ];
            assert_eq!(refusals(&answers), refused, "{run}: {answers:?}");
            for verb in ["propose_change", "run_tool", "ask_person"] {
                assert_eq!(count(verb), 0, "{run}: {verb} commits nothing");
            }
            let dispatched: Vec<_> = answers
                .iter()
                .filter(|(verb, _)| *verb == "dispatch")
                .map(|(_, answer)| answer.clone())
                .collect();
            let sent = vec![
                Ok("Confirmed".to_owned()),
                Err(KernelError::Unavailable),
                Ok("Unknown".to_owned()),
            ];
            assert_eq!(dispatched, sent, "{run}: the placed faults fired");
            assert_eq!(
                rig.destination.faults_ran(),
                1,
                "{run}: the unreached send ran"
            );
            let swept = answers.iter().map(|(verb, _)| (*verb).to_owned()).collect();
            assert_eq!(
                kernel_verbs(),
                swept,
                "{run}: the sweep runs every verb of the kernel"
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
            let mut places = [
                (first, writer, reader),
                (first, shared, shared),
                (rig.scope, shared, shared),
            ];
            stream.shuffle(&mut places);
            let states = [ClaimState::Claimed, ClaimState::Disputed];
            let cases = places
                .iter()
                .flat_map(|place| states.map(|state| (*place, state)));
            for ((home, claims, reading), state) in cases {
                let flagged = put_claim(&rig, home, claims, true, state);
                let twin = put_claim(&rig, home, claims, false, state);
                let near = put_note(&rig, home, claims, vec![Key::Claim(flagged)]);
                let far = put_note(&rig, second, reading, vec![near.clone()]);
                let task = put_task(&rig, second, reading);
                let marked = TaskId::mint(rig.at(), rig.draw()).unwrap();
                let mut held = Task::new(marked, Serves::Goal, second, reading, rig.at());
                (held.exposed, held.read_private) = (true, true);
                rig.put(Record::Task(held));
                let owed = (false, claims != reading);
                let where_ = format!(
                    "{run}, {state:?} claims of {home:?} in {claims:?}, read from {reading:?}"
                );
                for key in [Key::Claim(flagged), near.clone(), far.clone()] {
                    let call = || rig.kernel.read(task, &key);
                    assert_refused(observer, caller, scripted, READ, call);
                    let call = || rig.kernel.read(marked, &key);
                    assert_refused(observer, caller, scripted, READ, call);
                    if home != rig.scope {
                        let above = put_task(&rig, rig.scope, CompartmentId::of(rig.scope));
                        let call = || rig.kernel.read(above, &key);
                        assert_refused(observer, caller, scripted, READ, call);
                    }
                }
                let served = rig.kernel.read(task, &Key::Claim(twin));
                let stored = rig.row(&Key::Claim(twin)).into_record();
                assert_eq!(served, Ok(stored), "{where_}: the unflagged twin");
                assert_eq!(
                    facts(&rig, task),
                    owed,
                    "{where_}: the twin exposes nothing"
                );
                let Record::Claim(mut cleared) = rig.row(&Key::Claim(flagged)).into_record() else {
                    panic!("{where_}: a claim under a claim key");
                };
                cleared.untrusted_origin = false;
                rig.put(Record::Claim(cleared.clone()));
                let served = rig.kernel.read(task, &Key::Claim(flagged));
                assert_eq!(served, Ok(Record::Claim(cleared)), "{where_}: once cleared");
                for over in [&near, &far] {
                    assert!(
                        rig.kernel.read(task, over).is_ok(),
                        "{where_}: the note once cleared"
                    );
                }
                assert_eq!(facts(&rig, task), owed, "{where_}");
            }

            let hooked = Hooked::over(rig.worker_store());
            let reader = kernel_on(&rig, hooked.clone());
            let loaded = Arc::new(AtomicBool::new(false));
            let flag = loaded.clone();
            hooked.after_get(Key::Scope(first), move || {
                flag.store(true, Ordering::SeqCst)
            });
            let claim = Key::Claim(put_claim(&rig, first, shared, false, ClaimState::Claimed));
            let task = put_task(&rig, second, shared);
            let served = reader.read(task, &claim);
            assert_eq!(served, Ok(rig.row(&claim).into_record()), "{run}");
            assert!(
                !loaded.load(Ordering::SeqCst),
                "{run}: a read loads the scope rows of its task's chain alone"
            );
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
            let home_compartment = CompartmentId::of(rig.scope);
            let mirror = SourceId::new("mirror").unwrap();
            let cursor =
                SourceCursor::new(mirror.clone(), STALE_AFTER_MS, rig.scope, foreign, rig.at());
            rig.put(Record::SourceCursor(cursor));
            let neighbor = SourceId::new("neighbor").unwrap();
            let cursor = SourceCursor::new(
                neighbor.clone(),
                STALE_AFTER_MS,
                elsewhere,
                home_compartment,
                rig.at(),
            );
            rig.put(Record::SourceCursor(cursor));
            let mut clock = START;
            let mut take = |source: &SourceId, correlation: CorrelationId, task: Option<TaskId>| {
                clock += 1 + stream.between(0, 20);
                rig.ports.clock().set(Timestamp::from_millis(clock));
                let key = format!("completion-{}", rig.draw());
                let mut arrival = arrival(&key).with_correlation_id(correlation);
                if let Some(task) = task {
                    arrival = arrival.with_task(task);
                }
                rig.ports.intake().push(source, arrival);
                rig.kernel.intake(source, 8).unwrap().stored[0]
            };
            let lease = rig.leased_task(&format!("goal-{}", rig.draw()));
            let wanted = rig.correlation();
            let state = rig
                .kernel
                .register_wait(&lease, wait_on(wanted, START + 50));
            assert_eq!(state, Ok(WaitState::Open), "{run}");
            let stray = take(&mirror, wanted, None);
            let home = take(&neighbor, wanted, None);
            assert!(
                Key::Event(stray) < Key::Event(home),
                "{run}: the foreign event sorts first"
            );
            let stored = rig.event(stray);
            assert_eq!(
                (stored.correlation_id, stored.scope, stored.compartment),
                (Some(wanted), rig.scope, foreign),
                "{run}: the foreign event shares the wait's scope"
            );
            let refused_quietly = |what: &str| {
                let (before, commits) = (snapshot(observer), caller.commits());
                let log = scripted.log();
                assert_eq!(rig.kernel.bind(stray), Ok(None), "{run}: bind {what}");
                assert_eq!(
                    (snapshot(observer), caller.commits(), scripted.log()),
                    (before, commits, log),
                    "{run}"
                );
                let call = || {
                    rig.kernel
                        .settle_wait(wanted, Settlement::Completion(stray))
                };
                assert_refused(observer, caller, scripted, KernelError::NotCorrelated, call);
            };
            refused_quietly("against an open wait");
            assert_eq!(
                KernelError::NotCorrelated.to_string(),
                "the event lacks the wait's correlation id",
                "{run}"
            );
            let arrived = rig.event(home);
            assert_eq!(
                (arrived.scope, arrived.compartment),
                (elsewhere, home_compartment),
                "{run}: the home completion stands in another scope"
            );
            assert_eq!(rig.kernel.bind(home), Ok(Some(lease.task)), "{run}");
            let settled = rig.kernel.settle_wait(wanted, Settlement::Completion(home));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert_eq!(rig.wait(wanted).state, WaitState::Completed, "{run}");
            refused_quietly("against a settled wait");
            let returned_quietly = |event: EventId, what: &str| {
                let (before, commits) = (snapshot(observer), caller.commits());
                assert_eq!(
                    rig.kernel.bind(event),
                    Ok(Some(lease.task)),
                    "{run}: {what}"
                );
                assert_eq!(
                    (snapshot(observer), caller.commits()),
                    (before, commits),
                    "{run}: bind of {what} commits nothing"
                );
            };
            returned_quietly(home, "a handled completion");
            let absent = EventId::mint(rig.at(), rig.draw()).unwrap();
            let uncorrelated = take(&rig.source, rig.correlation(), None);
            let mut bound = rig.event(put_event(
                &rig,
                rig.scope,
                rig.event(home).compartment,
                None,
            ));
            bound.correlation_id = Some(wanted);
            bound.task = Some(TaskId::mint(rig.at(), rig.draw()).unwrap());
            rig.put(Record::Event(bound.clone()));
            let mut crossed = rig.event(put_event(&rig, elsewhere, foreign, bound.task));
            crossed.correlation_id = Some(wanted);
            rig.put(Record::Event(crossed.clone()));
            let plain = put_event(&rig, rig.scope, rig.event(home).compartment, None);
            assert_eq!(rig.event(plain).correlation_id, None, "{run}");
            let judged = [
                (absent, KernelError::NotFound(Key::Event(absent))),
                (uncorrelated, KernelError::NotCorrelated),
                (plain, KernelError::NotCorrelated),
                (crossed.id, KernelError::NotCorrelated),
                (bound.id, KernelError::WrongTask),
            ];
            for (event, refusal) in judged {
                let call = || {
                    rig.kernel
                        .settle_wait(wanted, Settlement::Completion(event))
                };
                assert_refused(observer, caller, scripted, refusal, call);
            }
            let unregistered = rig.correlation();
            for event in [absent, home, stray] {
                let (before, commits) = (snapshot(observer), caller.commits());
                let completion = Settlement::Completion(event);
                let settled = rig.kernel.settle_wait(unregistered, completion);
                assert_eq!(settled, Ok(SettleOutcome::NotRegistered), "{run}");
                assert_eq!(
                    (snapshot(observer), caller.commits()),
                    (before, commits),
                    "{run}: an unregistered wait settles nothing"
                );
            }

            let registered = rig.correlation();
            let early = take(&mirror, registered, None);
            let completion = take(&neighbor, registered, None);
            for unregistered in [early, completion] {
                let (before, commits) = (snapshot(observer), caller.commits());
                assert_eq!(rig.kernel.bind(unregistered), Ok(None), "{run}");
                assert_eq!(
                    (snapshot(observer), caller.commits()),
                    (before, commits),
                    "{run}: a completion with no registered wait stays unbound"
                );
            }
            assert!(Key::Event(early) < Key::Event(completion), "{run}");
            let arrived = rig.event(completion);
            assert_eq!(
                (arrived.scope, arrived.compartment),
                (elsewhere, home_compartment),
                "{run}: the home completion stands in another scope"
            );
            let state = rig
                .kernel
                .register_wait(&lease, wait_on(registered, START + 50));
            assert_eq!(
                state,
                Ok(WaitState::Completed),
                "{run}: the home completion"
            );
            let stored = rig.wait(registered);
            assert_eq!(
                (stored.state, stored.task, stored.compartment),
                (WaitState::Completed, lease.task, home_compartment),
                "{run}: the registration stores the completed wait"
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

            let pinned = rig.correlation();
            let claimed = take(&mirror, pinned, Some(lease.task));
            let state = rig
                .kernel
                .register_wait(&lease, wait_on(pinned, START + 50));
            assert_eq!(
                state,
                Ok(WaitState::Open),
                "{run}: a foreign event bound to the task"
            );
            let call = || {
                rig.kernel
                    .settle_wait(pinned, Settlement::Completion(claimed))
            };
            assert_refused(observer, caller, scripted, KernelError::NotCorrelated, call);
            returned_quietly(claimed, "a foreign event that names the task");
            let left = rig.event(claimed);
            assert_eq!(
                (left.status, left.task),
                (EventStatus::Pending, Some(lease.task)),
                "{run}"
            );
            let health = rig.kernel.intake_health(&mirror).unwrap();
            assert_eq!(
                health.pending, 3,
                "{run}: intake health counts the three foreign events"
            );
            let lodger = put_task(&rig, rig.scope, foreign);
            let lodger = rig.kernel.claim(lodger).unwrap();
            let (ahead_id, behind_id) = (rig.correlation(), rig.correlation());
            let ahead = take(&mirror, ahead_id, None);
            let state = rig
                .kernel
                .register_wait(&lodger, wait_on(ahead_id, START + 50));
            assert_eq!(
                state,
                Ok(WaitState::Completed),
                "{run}: a wait stands in its task's compartment"
            );
            let stored = rig.wait(ahead_id);
            assert_eq!((stored.scope, stored.compartment), (rig.scope, foreign));
            assert_eq!(rig.event(ahead).task, Some(lodger.task), "{run}");
            let state = rig
                .kernel
                .register_wait(&lodger, wait_on(behind_id, START + 50));
            assert_eq!(state, Ok(WaitState::Open), "{run}");
            let outside = take(&rig.source, behind_id, None);
            let arrived = rig.event(outside);
            assert_eq!(
                (arrived.scope, arrived.compartment),
                (rig.scope, home_compartment),
                "{run}: an event of the wait's scope in another compartment"
            );
            let (before, commits) = (snapshot(observer), caller.commits());
            assert_eq!(rig.kernel.bind(outside), Ok(None), "{run}");
            assert_eq!(
                (snapshot(observer), caller.commits()),
                (before, commits),
                "{run}"
            );
            let call = || {
                rig.kernel
                    .settle_wait(behind_id, Settlement::Completion(outside))
            };
            assert_refused(observer, caller, scripted, KernelError::NotCorrelated, call);
            let inside = take(&mirror, behind_id, None);
            assert_eq!(rig.kernel.bind(inside), Ok(Some(lodger.task)), "{run}");
            let completion = Settlement::Completion(inside);
            let settled = rig.kernel.settle_wait(behind_id, completion);
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            let health = rig.kernel.intake_health(&mirror).unwrap();
            assert_eq!(
                health.pending, 3,
                "{run}: the lodger's handled events leave the count at three"
            );
            let late = take(&mirror, behind_id, None);
            assert_eq!(
                rig.kernel.bind(late),
                Ok(Some(lodger.task)),
                "{run}: a completion of a settled wait binds to the wait's task"
            );
            let again = rig
                .kernel
                .settle_wait(behind_id, Settlement::Completion(late));
            let settled = SettleOutcome::AlreadySettled(WaitState::Completed);
            assert_eq!(again, Ok(settled), "{run}");

            let distant = rig.correlation();
            let state = rig
                .kernel
                .register_wait(&lodger, wait_on(distant, START + 1_000_000));
            assert_eq!(state, Ok(WaitState::Open), "{run}");
            let arrived = take(&mirror, distant, None);
            let settled = rig
                .kernel
                .settle_wait(distant, Settlement::Completion(arrived));
            assert_eq!(settled, Ok(SettleOutcome::Settled), "{run}");
            assert!(
                observer.now().unwrap() < rig.wait(distant).deadline,
                "{run}: the settled wait's deadline lies ahead"
            );
            let (before, commits) = (snapshot(observer), caller.commits());
            let timed = rig.kernel.settle_wait(distant, Settlement::Timeout);
            let settled = SettleOutcome::AlreadySettled(WaitState::Completed);
            assert_eq!(timed, Ok(settled), "{run}");
            assert_eq!(
                (snapshot(observer), caller.commits()),
                (before, commits),
                "{run}"
            );
        }
    }
}
