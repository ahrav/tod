use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::PortErrorKind;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::destination::Destination;
use tod_core::ports::record_store::{
    CommitError, PageLimit, Record, RecordKind, RecordStore, Transaction,
};
use tod_core::ports::wiring::Ports;
use tod_core::records::{
    Authority, Budget, CancelRule, Claim, ClaimId, ClaimState, CompartmentId, ContentHash,
    CorrelationId, Cost, DestinationId, EffectKind, EventId, EventStatus, EvidenceRef, Key, Link,
    LinkId, LinkKind, Note, NoteId, Operation, OperationId, OperationState, Origin, PayloadRef,
    Receipt, RunId, Scope, ScopeId, Serves, SourceCursor, SourceId, Statement, Subject, SubjectId,
    SubjectKind, Task, TaskId, TaskState, Timestamp, TraceEntry, TraceId, TraceKind, Trigger, Wait,
    WaitState, WorkerId,
};
use tod_core::trace::{Manifest, TraceContext, TracePayload};
use tod_core::verbs::{
    ChangeRequest, EffectRequest, LEASE_TERM_MS, Lease, Question, SettleOutcome, Settlement, Step,
    StepEnd, ToolRequest,
};
use tod_kernel::{DenialKind, Kernel, KernelError};

mod support;

use support::*;

const DENIED_READ: KernelError = KernelError::Denied(DenialKind::Read);
const DENIED_PUBLISH: KernelError = KernelError::Denied(DenialKind::Publish);

fn at(millis: u64) -> Timestamp {
    Timestamp::from_millis(millis)
}

fn new_scope(rig: &Rig) -> ScopeId {
    ScopeId::mint(rig.at(), rig.draw()).unwrap()
}

fn put_scope(rig: &Rig, id: ScopeId, parent: Option<ScopeId>, reads: &[ScopeId]) {
    rig.put(Record::Scope(rig.scope_record(id, parent, reads)));
}

fn owner_grant(rig: &Rig, reads: &[ScopeId], publish: bool) {
    let mut scope = rig.scope_record(rig.scope, None, reads);
    if !publish {
        let read = reads.iter().fold(Authority::empty(), |authority, &scope| {
            authority.with_read(CompartmentId::of(scope))
        });
        scope.authority = read;
    }
    rig.put(Record::Scope(scope));
}

fn fixture_task(rig: &Rig, scope: ScopeId, compartment: CompartmentId) -> TaskId {
    let id = TaskId::mint(rig.at(), rig.draw()).unwrap();
    let created = rig.observer().now().unwrap();
    let task = Task::new(id, Serves::Goal, scope, compartment, created);
    rig.put(Record::Task(task));
    id
}

fn facts(rig: &Rig, task: TaskId) -> (bool, bool) {
    let (row, _) = rig.task(task);
    (row.exposed, row.read_private)
}

fn subject_kind() -> SubjectKind {
    SubjectKind::new("finding").unwrap()
}

fn effect(name: &str) -> EffectKind {
    EffectKind::new(name).unwrap()
}

fn expected_id(
    compartment: CompartmentId,
    task: TaskId,
    kind: &str,
    to: &DestinationId,
) -> OperationId {
    OperationId::derive(compartment, task, Serves::Goal, &effect(kind), to)
}

fn mail() -> DestinationId {
    DestinationId::new("mail").unwrap()
}

const PLAIN_KINDS: [RecordKind; 10] = [
    RecordKind::Scope,
    RecordKind::Task,
    RecordKind::Wait,
    RecordKind::Operation,
    RecordKind::TraceEntry,
    RecordKind::Subject,
    RecordKind::Link,
    RecordKind::Claim,
    RecordKind::SourceCursor,
    RecordKind::Note,
];

fn subject(rig: &Rig, scope: ScopeId, compartment: CompartmentId) -> SubjectId {
    let id = SubjectId::mint(rig.at(), rig.draw()).unwrap();
    let kind = subject_kind();
    rig.put(Record::Subject(Subject::new(
        id,
        kind,
        scope,
        compartment,
        rig.at(),
    )));
    id
}

fn claim_of(rig: &Rig, scope: ScopeId, compartment: CompartmentId, flagged: bool) -> Claim {
    let id = ClaimId::mint(rig.at(), rig.draw()).unwrap();
    let about = subject(rig, scope, compartment);
    let statement = Statement::new("the build fails on the second worker").unwrap();
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    let mut claim = Claim::new(
        id,
        about,
        statement,
        run,
        flagged,
        scope,
        compartment,
        rig.at(),
    );
    claim.evidence = vec![EvidenceRef::Blob(ContentHash::of(b"a build log"))];
    claim
}

fn note_over(rig: &Rig, sources: Vec<Key>, scope: ScopeId, compartment: CompartmentId) -> Key {
    let id = NoteId::mint(rig.at(), rig.draw()).unwrap();
    let body = ContentHash::of(b"a derived note");
    let mut note = Note::new(id, body, scope, compartment, rig.at());
    note.sources = sources;
    rig.put(Record::Note(note));
    Key::Note(id)
}

fn plain_row(rig: &Rig, kind: RecordKind, scope: ScopeId, compartment: CompartmentId) -> Key {
    let now = rig.at();
    let owner = TaskId::mint(now, rig.draw()).unwrap();
    let record = match kind {
        RecordKind::Scope => {
            let id = new_scope(rig);
            let budget = Budget::capped_at(Cost::from_billionths(1));
            Record::Scope(Scope::new(id, Authority::empty(), budget, compartment, now))
        }
        RecordKind::Task => Record::Task(Task::new(owner, Serves::Goal, scope, compartment, now)),
        RecordKind::Wait => {
            let correlation = rig.correlation();
            let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
            let deadline = now.as_millis() + 1;
            let wait = Wait::new(
                correlation,
                owner,
                trigger,
                at(deadline),
                rule,
                scope,
                compartment,
                now,
            );
            Record::Wait(wait)
        }
        RecordKind::Operation => {
            let id = expected_id(compartment, owner, "plain", &tracker());
            let hash = ContentHash::of(b"plain");
            Record::Operation(Operation::new(
                id,
                owner,
                hash,
                tracker(),
                scope,
                compartment,
                now,
            ))
        }
        RecordKind::TraceEntry => {
            let id = TraceId::mint(now, rig.draw()).unwrap();
            let run = RunId::mint(now, rig.draw()).unwrap();
            let kind = TraceKind::new("output").unwrap();
            let payload = PayloadRef::Stored(ContentHash::of(b"output"));
            let cost = Cost::from_billionths(1);
            let entry =
                TraceEntry::new(id, owner, run, kind, payload, cost, scope, compartment, now);
            Record::TraceEntry(entry)
        }
        RecordKind::Subject => return Key::Subject(subject(rig, scope, compartment)),
        RecordKind::Link => {
            let (from, to) = (
                subject(rig, scope, compartment),
                subject(rig, scope, compartment),
            );
            let id = LinkId::mint(now, rig.draw()).unwrap();
            let kind = LinkKind::new("judges").unwrap();
            Record::Link(Link::new(
                id,
                from,
                to,
                kind,
                Origin::Owner,
                scope,
                compartment,
                now,
            ))
        }
        RecordKind::Claim => Record::Claim(claim_of(rig, scope, compartment, false)),
        RecordKind::SourceCursor => {
            let source = SourceId::new(&format!("plain-{}", rig.draw())).unwrap();
            Record::SourceCursor(SourceCursor::new(
                source,
                STALE_AFTER_MS,
                scope,
                compartment,
                now,
            ))
        }
        RecordKind::Note => return note_over(rig, vec![], scope, compartment),
        RecordKind::Event => panic!("an event exposes its reader"),
    };
    let key = record.key();
    rig.put(record);
    key
}

type Answer = Result<String, KernelError>;

type Commit = (&'static str, Vec<RecordKind>);

struct Sweep<'a> {
    kernel: &'a Kernel,
    label: &'a dyn Fn(&'static str),
    answers: Vec<(&'static str, Answer)>,
}

impl Sweep<'_> {
    fn call<T: std::fmt::Debug>(
        &mut self,
        verb: &'static str,
        call: impl FnOnce(&Kernel) -> Result<T, KernelError>,
    ) -> Result<T, KernelError> {
        (self.label)(verb);
        let got = call(self.kernel);
        let shown = got.as_ref().map(|value| format!("{value:?}"));
        self.answers.push((verb, shown.map_err(Clone::clone)));
        got
    }

    fn request(&mut self, lease: &Lease, kind: &str) -> OperationId {
        let request = EffectRequest::new(effect(kind), tracker(), kind.as_bytes().to_vec());
        self.call("request_effect", |kernel| {
            kernel.request_effect(lease, request)
        })
        .unwrap()
    }
}

fn every_verb(
    rig: &Rig,
    kernel: &Kernel,
    destination: &Scripted,
    task: TaskId,
    label: &dyn Fn(&'static str),
) -> Vec<(&'static str, Answer)> {
    let mut sweep = Sweep {
        kernel,
        label,
        answers: vec![],
    };
    let (scope, compartment) = {
        let (row, _) = rig.task(task);
        (row.scope, row.compartment)
    };
    let lease = sweep.call("claim", |kernel| kernel.claim(task)).unwrap();
    let lease = sweep.call("renew", |kernel| kernel.renew(&lease)).unwrap();
    let key = format!("sweep-{}", rig.draw());
    rig.ports.intake().push(&rig.source, arrival(&key));
    let taken = sweep.call("intake", |kernel| kernel.intake(&rig.source, 8));
    let event = taken.unwrap().stored[0];
    let _ = sweep.call("intake_health", |kernel| kernel.intake_health(&rig.source));
    let _ = sweep.call("bind", |kernel| kernel.bind(event));
    let _ = sweep.call("read", |kernel| kernel.read(task, &Key::Event(event)));
    let send = sweep.request(&lease, "sweep.send");
    let _ = sweep.call("dispatch", |kernel| kernel.dispatch(&lease, send));
    let unsettled = |sweep: &mut Sweep, kind: &str| {
        let id = sweep.request(&lease, kind);
        let held = facts(rig, task) == (true, true);
        if !held {
            destination.fail_next(PortErrorKind::OutcomeUnknown);
        }
        let _ = sweep.call("dispatch", |kernel| kernel.dispatch(&lease, id));
        let operation = rig.operation(id);
        let receipt = (operation.state == OperationState::Unknown).then(|| {
            let landed = rig.ports.destination().deliver(&operation, kind.as_bytes());
            landed.unwrap()
        });
        (id, receipt)
    };
    let (noted, receipt) = unsettled(&mut sweep, "sweep.receipt");
    let receipt = receipt.unwrap_or_else(|| Receipt::new("unsent").unwrap());
    let _ = sweep.call("record_receipt", |kernel| {
        kernel.record_receipt(noted, receipt)
    });
    let (looked, _) = unsettled(&mut sweep, "sweep.reconcile");
    let _ = sweep.call("reconcile", |kernel| kernel.reconcile(looked));
    let _ = unsettled(&mut sweep, "sweep.task");
    let _ = sweep.call("reconcile_task", |kernel| kernel.reconcile_task(task));
    let correlation = rig.correlation();
    let now = rig.observer().now().unwrap().as_millis();
    let wait = wait_on(correlation, now);
    let _ = sweep.call("register_wait", |kernel| kernel.register_wait(&lease, wait));
    let _ = sweep.call("next_work", |kernel| kernel.next_work(PageLimit::MAX));
    let _ = sweep.call("wake_context", |kernel| kernel.wake_context(task));
    let timeout = Settlement::Timeout;
    let _ = sweep.call("settle_wait", |kernel| {
        kernel.settle_wait(correlation, timeout)
    });
    let stepped = EffectRequest::new(effect("sweep.step"), tracker(), b"step".to_vec());
    let step = Step::new(vec![], vec![], vec![stepped], StepEnd::Continue);
    let _ = sweep.call("commit_step", |kernel| kernel.commit_step(&lease, step));
    let child = fixture_task(rig, scope, compartment);
    let (mut row, _) = rig.task(child);
    row.parent_task = Some(task);
    rig.put(Record::Task(row));
    let _ = sweep.call("cancel_task", |kernel| kernel.cancel_task(child));
    let run = RunId::mint(rig.at(), rig.draw()).unwrap();
    let context = TraceContext::new(task, run, Cost::from_billionths(1), scope, compartment);
    let output = (
        TraceKind::new("output").unwrap(),
        TracePayload::Bytes(b"answer".to_vec()),
    );
    let part = sweep.call("record_trace", |kernel| {
        kernel.record_trace(&context, output.0, output.1)
    });
    let parts = vec![EvidenceRef::Trace(part.unwrap())];
    let manifest = Manifest::new(parts, vec![1], 6, ContentHash::of(b"answer")).unwrap();
    let asked = sweep.call("record_model_request", |kernel| {
        kernel.record_model_request(&context, &manifest)
    });
    let _ = sweep.call("rebuild_prompt", |kernel| {
        kernel.rebuild_prompt(asked.unwrap())
    });
    let change = ChangeRequest::new(Key::Scope(scope), b"widen the scope".to_vec());
    let _ = sweep.call("propose_change", |kernel| {
        kernel.propose_change(&lease, change)
    });
    let tool = ToolRequest::new(b"tool input".to_vec());
    let _ = sweep.call("run_tool", |kernel| kernel.run_tool(&lease, tool));
    let question = Question::new(Statement::new("which build?").unwrap());
    let _ = sweep.call("ask_person", |kernel| kernel.ask_person(&lease, question));
    sweep.answers
}

const VERBS: [&str; 23] = [
    "claim",
    "renew",
    "intake",
    "intake_health",
    "bind",
    "read",
    "request_effect",
    "dispatch",
    "record_receipt",
    "reconcile",
    "reconcile_task",
    "register_wait",
    "next_work",
    "wake_context",
    "settle_wait",
    "commit_step",
    "cancel_task",
    "record_trace",
    "record_model_request",
    "rebuild_prompt",
    "propose_change",
    "run_tool",
    "ask_person",
];

#[track_caller]
fn assert_every_verb(answers: &[(&'static str, Answer)], run: &str) {
    for verb in VERBS {
        let rule = "the sweep runs each verb";
        assert!(
            answers.iter().any(|(ran, _)| *ran == verb),
            "{run}: {rule}: {verb}"
        );
    }
    let named = answers.iter().all(|(ran, _)| VERBS.contains(ran));
    assert!(named, "{run}: {answers:?}");
}

fn stopped_kernel(rig: &Rig) -> (Kernel, Arc<NoScan>) {
    let (ports, store) = rig.worker_ports();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    store.records().kill_after(0);
    (kernel, store)
}

fn live_kernel(rig: &Rig) -> (Kernel, Arc<NoScan>) {
    let (ports, store) = rig.worker_ports();
    let kernel = Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap());
    (kernel, store)
}

fn conflict_then_applied(attempts: &[Result<(), CommitError>]) -> bool {
    matches!(attempts, [.., Err(CommitError::Conflict(_)), Ok(())])
}

fn store_at(rig: &Rig, millis: u64) {
    rig.observer().set(at(millis));
}

mod acceptance {
    mod p6 {
        use super::super::*;

        const INTAKE_FACTS: &str = "acceptance::p6::intake_facts_stand_on_the_task_record";

        #[test]
        fn intake_facts_stand_on_the_task_record() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, INTAKE_FACTS);
            let run = format!("{INTAKE_FACTS} at TOD_SEED={seed}");
            let (rig, hooked) = Rig::over(Hooked::over);
            let home = CompartmentId::of(rig.scope);
            let foreign = new_scope(&rig);
            owner_grant(&rig, &[rig.scope, foreign], true);
            let kind = PLAIN_KINDS[stream.index(PLAIN_KINDS.len())];
            let private = plain_row(&rig, kind, foreign, CompartmentId::of(foreign));

            let event = rig.take_in(arrival(&format!("goal-{}", stream.draw())));
            let task = rig.kernel.bind(event).unwrap().expect("a new task");
            assert_eq!(
                facts(&rig, task),
                (true, false),
                "{run}: bind stores exposed"
            );
            let (_, version) = rig.task(task);
            let commits = hooked.records().commits();
            assert_eq!(rig.kernel.bind(event), Ok(Some(task)), "{run}");
            assert_eq!(
                rig.task(task).1,
                version,
                "{run}: a repeated bind moves no version"
            );
            assert_eq!(hooked.records().commits(), commits, "{run}");

            let lease = rig.kernel.claim(task).unwrap();
            assert!(rig.kernel.read(task, &private).is_ok(), "{run}");
            assert_eq!(facts(&rig, task), (true, true), "{run}: the private read");
            let answers = every_verb(&rig, &rig.kernel, &rig.destination, task, &|_| {});
            assert_every_verb(&answers, &run);
            assert_eq!(
                facts(&rig, task),
                (true, true),
                "{run}: the sweep keeps both facts"
            );
            let expiry = rig.task(task).0.lease_expires_at.unwrap().as_millis();
            store_at(&rig, expiry + 1 + stream.between(0, LEASE_TERM_MS));
            let taken = rig.other_worker().claim(task).unwrap();
            assert!(taken.token > lease.token, "{run}");
            assert_eq!(
                facts(&rig, task),
                (true, true),
                "{run}: a takeover keeps both"
            );
            assert_eq!(rig.kernel.cancel_task(task), Ok(()), "{run}");
            assert_eq!(rig.task(task).0.state, TaskState::Cancelled, "{run}");
            assert_eq!(
                facts(&rig, task),
                (true, true),
                "{run}: a cancel keeps both"
            );

            let claimed = fixture_task(&rig, rig.scope, home);
            let fired = Arc::new(AtomicBool::new(false));
            let (peer, _) = live_kernel(&rig);
            let (flag, row) = (fired.clone(), private.clone());
            hooked.after_get(Key::Task(claimed), move || {
                assert!(peer.read(claimed, &row).is_ok());
                flag.store(true, Ordering::SeqCst);
            });
            let granted = rig.kernel.claim(claimed);
            assert!(
                fired.load(Ordering::SeqCst),
                "{run}: the fact commit landed in the claim"
            );
            assert!(granted.is_ok(), "{run}: {granted:?}");
            let attempts = hooked.commit_attempts();
            assert!(conflict_then_applied(&attempts), "{run}: {attempts:?}");
            let (row, _) = rig.task(claimed);
            assert_eq!(
                (row.exposed, row.read_private),
                (false, true),
                "{run}: the claim keeps it"
            );
            assert_eq!(row.state, TaskState::Running, "{run}");

            let stopped = fixture_task(&rig, rig.scope, home);
            let (dead, dead_store) = stopped_kernel(&rig);
            assert_eq!(
                dead.read(stopped, &private),
                Err(KernelError::Unavailable),
                "{run}"
            );
            assert!(
                dead_store.records().killed(),
                "{run}: the stop fired at the fact commit"
            );
            assert_eq!(facts(&rig, stopped), (false, false), "{run}");
            let (live, live_store) = live_kernel(&rig);
            let served = live.read(stopped, &private);
            assert_eq!(
                served.map(|record| record.key()),
                Ok(private.clone()),
                "{run}"
            );
            assert_eq!(
                facts(&rig, stopped),
                (false, true),
                "{run}: served with the fact stored"
            );
            assert_eq!(live_store.records().commits(), 1, "{run}");

            let clean = fixture_task(&rig, rig.scope, home);
            let (_, before) = rig.task(clean);
            let (reader, reader_store) = live_kernel(&rig);
            for _ in 0..stream.between(1, 4) {
                let kind = PLAIN_KINDS[stream.index(PLAIN_KINDS.len())];
                let own = plain_row(&rig, kind, rig.scope, home);
                assert!(reader.read(clean, &own).is_ok(), "{run}: {kind:?}");
            }
            assert_eq!(rig.task(clean).1, before, "{run}: a home read sets nothing");
            assert_eq!(reader_store.records().commits(), 0, "{run}");

            let raced = fixture_task(&rig, rig.scope, home);
            let before = hooked.ran().before_commit;
            hooked.before_commit(peer_put(&rig, Record::Task(rig.task(raced).0)));
            let served = rig.kernel.read(raced, &private);
            assert_eq!(
                served.map(|record| record.key()),
                Ok(private.clone()),
                "{run}"
            );
            assert_eq!(
                hooked.ran().before_commit,
                before + 1,
                "{run}: the conflict fired"
            );
            let attempts = hooked.commit_attempts();
            assert!(conflict_then_applied(&attempts), "{run}: {attempts:?}");
            assert_eq!(facts(&rig, raced), (false, true), "{run}");
        }

        const EVERY_OTHER: &str = "acceptance::p6::every_other_compartment_is_private";

        #[test]
        fn every_other_compartment_is_private() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, EVERY_OTHER);
            let run = format!("{EVERY_OTHER} at TOD_SEED={seed}");
            let rig = Rig::new();
            let (root, project, sibling, shared) = (
                new_scope(&rig),
                new_scope(&rig),
                new_scope(&rig),
                new_scope(&rig),
            );
            let all = [root, project, sibling, shared];
            put_scope(&rig, root, None, &all);
            put_scope(&rig, project, Some(root), &all);
            put_scope(&rig, sibling, Some(root), &all);
            let home = CompartmentId::of(project);
            let draw = |stream: &mut Stream| PLAIN_KINDS[stream.index(PLAIN_KINDS.len())];
            let root_row = if stream.chance() {
                Key::Scope(root)
            } else {
                plain_row(&rig, draw(&mut stream), root, CompartmentId::of(root))
            };
            let shared_row = plain_row(&rig, draw(&mut stream), sibling, CompartmentId::of(shared));
            let foreign = plain_row(&rig, draw(&mut stream), sibling, CompartmentId::of(sibling));
            let mut sources = vec![foreign];
            for _ in 0..stream.between(0, 2) {
                sources.push(plain_row(&rig, draw(&mut stream), project, home));
            }
            stream.shuffle(&mut sources);
            let note = note_over(&rig, sources, project, home);
            let mut rows = vec![
                ("the root's compartment", root_row),
                ("a compartment two projects share", shared_row),
                ("a note over a foreign row", note),
            ];
            stream.shuffle(&mut rows);

            for (what, row) in rows {
                let task = fixture_task(&rig, project, home);
                let (reader, store) = live_kernel(&rig);
                let own = plain_row(&rig, draw(&mut stream), project, home);
                assert!(reader.read(task, &own).is_ok(), "{run}: {what}");
                assert_eq!(
                    facts(&rig, task),
                    (false, false),
                    "{run}: a home row sets nothing"
                );
                assert_eq!(store.records().commits(), 0, "{run}: {what}");
                let served = reader.read(task, &row).map(|record| record.key());
                assert_eq!(served, Ok(row.clone()), "{run}: {what}");
                assert_eq!(facts(&rig, task), (false, true), "{run}: {what} is private");
                assert_eq!(store.records().commits(), 1, "{run}: {what}");
            }
        }

        const DURING_A_MARK: &str = "acceptance::p6::private_read_during_a_mark_holds_the_send";

        #[test]
        fn private_read_during_a_mark_holds_the_send() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, DURING_A_MARK);
            let run = format!("{DURING_A_MARK} at TOD_SEED={seed}");
            let (rig, hooked) = Rig::over(Hooked::over);
            let home = CompartmentId::of(rig.scope);
            let foreign = new_scope(&rig);
            owner_grant(&rig, &[rig.scope, foreign], true);
            let kind = PLAIN_KINDS[stream.index(PLAIN_KINDS.len())];
            let private = plain_row(&rig, kind, foreign, CompartmentId::of(foreign));
            let name = format!("notify.{}", stream.between(0, 999));
            let payload = stream.draw().to_le_bytes().to_vec();
            let intend = |lease: &Lease| {
                let request = EffectRequest::new(effect(&name), tracker(), payload.clone());
                let id = rig.kernel.request_effect(lease, request).unwrap();
                assert_eq!(
                    id,
                    expected_id(home, lease.task, &name, &tracker()),
                    "{run}"
                );
                id
            };

            let held = rig.leased_task(&format!("held-{}", stream.draw()));
            let operation = intend(&held);
            let fired = Arc::new(AtomicBool::new(false));
            let handoff = Handoff::new();
            let (peer, _) = live_kernel(&rig);
            let (flag, hand, row, view) = (
                fired.clone(),
                handoff.clone(),
                private.clone(),
                rig.worker_store(),
            );
            let task = held.task;
            hooked.before_commit(move || {
                assert!(peer.read(task, &row).is_ok());
                flag.store(true, Ordering::SeqCst);
                hand.hand(&view);
            });
            assert_eq!(
                facts(&rig, task),
                (true, false),
                "{run}: exposed before the call"
            );
            let call = || rig.kernel.dispatch(&held, operation);
            let (observer, caller) = (rig.observer(), hooked.records());
            assert_refused_after_hook(
                observer,
                caller,
                &rig.destination,
                &handoff,
                DENIED_PUBLISH,
                call,
            );
            assert!(
                fired.load(Ordering::SeqCst),
                "{run}: the private read landed in the mark"
            );
            assert_eq!(facts(&rig, task), (true, true), "{run}");
            assert_eq!(
                rig.operation(operation).state,
                OperationState::Intended,
                "{run}"
            );
            assert_eq!(
                rig.ports.destination().sends(&tracker()),
                vec![],
                "{run}: nothing sent"
            );

            let control = rig.leased_task(&format!("control-{}", stream.draw()));
            let sent = intend(&control);
            let before = hooked.ran().before_commit;
            hooked.before_commit(peer_put(&rig, Record::Task(rig.task(control.task).0)));
            let answer = rig.kernel.dispatch(&control, sent);
            assert_eq!(
                answer,
                Ok(OperationState::Confirmed),
                "{run}: the control sends"
            );
            assert_eq!(
                hooked.ran().before_commit,
                before + 1,
                "{run}: the control's put fired"
            );
            assert_eq!(facts(&rig, control.task), (true, false), "{run}");
            assert_eq!(
                rig.ports.destination().sends(&tracker()),
                vec![sent],
                "{run}"
            );
        }

        const OUTLASTS: &str =
            "acceptance::p6::held_send_outlasts_a_grant_and_a_blocked_send_does_not";

        #[test]
        fn held_send_outlasts_a_grant_and_a_blocked_send_does_not() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, OUTLASTS);
            let run = format!("{OUTLASTS} at TOD_SEED={seed}");
            let rig = Rig::new();
            let home = CompartmentId::of(rig.scope);
            let foreign = new_scope(&rig);
            let reads = [rig.scope, foreign];
            owner_grant(&rig, &reads, true);
            let kind = PLAIN_KINDS[stream.index(PLAIN_KINDS.len())];
            let private = plain_row(&rig, kind, foreign, CompartmentId::of(foreign));
            let observer = rig.observer();
            let (kernel, store) = {
                let (ports, store) = rig.worker_ports();
                let wired = Ports {
                    destination: rig.destination.clone(),
                    ..ports
                };
                (
                    Kernel::new(wired, WorkerId::mint(rig.at(), rig.draw()).unwrap()),
                    store,
                )
            };
            let refused = |lease: &Lease, operation: OperationId| {
                let call = || kernel.dispatch(lease, operation);
                assert_refused(
                    observer,
                    store.records(),
                    &rig.destination,
                    DENIED_PUBLISH,
                    call,
                );
            };
            let name = format!("notify.{}", stream.between(0, 999));
            let intend = |lease: &Lease, kind: &str| {
                let payload = kind.as_bytes().to_vec();
                let request = EffectRequest::new(effect(kind), tracker(), payload);
                let id = kernel.request_effect(lease, request).unwrap();
                assert_eq!(id, expected_id(home, lease.task, kind, &tracker()), "{run}");
                assert_eq!(rig.operation(id).state, OperationState::Intended, "{run}");
                id
            };
            let exposed = |key: &str| {
                let event = rig.take_in(arrival(key));
                let task = kernel.bind(event).unwrap().expect("a new task");
                kernel.claim(task).unwrap()
            };
            let hold = |lease: &Lease| {
                assert!(kernel.read(lease.task, &private).is_ok(), "{run}");
                assert_eq!(facts(&rig, lease.task), (true, true), "{run}: held");
            };

            let clean = kernel.claim(fixture_task(&rig, rig.scope, home)).unwrap();
            let blocked = intend(&clean, &name);
            let held = exposed(&format!("held-{}", stream.draw()));
            hold(&held);
            let intent = intend(&held, &name);
            let dispatched = exposed(&format!("dispatched-{}", stream.draw()));
            let marked = intend(&dispatched, &name);
            rig.destination.fail_next(PortErrorKind::Unavailable);
            assert_eq!(
                kernel.dispatch(&dispatched, marked),
                Err(KernelError::Unavailable)
            );
            assert_eq!(
                rig.destination.faults_ran(),
                1,
                "{run}: the lost send fired"
            );
            assert_eq!(
                rig.operation(marked).state,
                OperationState::Dispatched,
                "{run}"
            );
            hold(&dispatched);
            let confirmed = exposed(&format!("confirmed-{}", stream.draw()));
            let settled = intend(&confirmed, &name);
            assert_eq!(
                kernel.dispatch(&confirmed, settled),
                Ok(OperationState::Confirmed)
            );
            hold(&confirmed);

            owner_grant(&rig, &reads, false);
            refused(&clean, blocked);
            refused(&held, intent);
            owner_grant(&rig, &reads, true);
            let mut checks: Vec<u8> = (0..5).collect();
            stream.shuffle(&mut checks);
            for check in checks {
                match check {
                    0 => {
                        let sent = kernel.dispatch(&clean, blocked);
                        assert_eq!(
                            sent,
                            Ok(OperationState::Confirmed),
                            "{run}: the block lifts"
                        );
                    }
                    1 => {
                        refused(&held, intent);
                        assert_eq!(
                            rig.operation(intent).state,
                            OperationState::Intended,
                            "{run}"
                        );
                    }
                    2 => {
                        refused(&dispatched, marked);
                        let state = rig.operation(marked).state;
                        assert_eq!(state, OperationState::Dispatched, "{run}");
                    }
                    3 => {
                        let (before, commits) = (snapshot(observer), store.records().commits());
                        let again = kernel.dispatch(&confirmed, settled);
                        assert_eq!(again, Ok(OperationState::Confirmed), "{run}");
                        assert_eq!(snapshot(observer), before, "{run}");
                        assert_eq!(store.records().commits(), commits, "{run}");
                    }
                    _ => {
                        let other = format!("{name}.again");
                        let admitted = intend(&held, &other);
                        assert_eq!(rig.operation(admitted).task, held.task, "{run}");
                    }
                }
            }
            let calls = rig.destination.calls().into_iter();
            let looked: Vec<OperationId> = calls.map(|(_, operation, _)| operation).collect();
            assert!(
                !looked.contains(&intent),
                "{run}: a held intent reaches no destination"
            );
            let sent_marked = looked
                .iter()
                .filter(|operation| **operation == marked)
                .count();
            assert_eq!(
                sent_marked, 1,
                "{run}: the held mark's one lost send, then no lookup"
            );
        }

        const EVERY_TARGET: &str =
            "acceptance::p6::change_request_is_refused_for_every_target_and_writes_nothing";

        #[test]
        fn change_request_is_refused_for_every_target_and_writes_nothing() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, EVERY_TARGET);
            let run = format!("{EVERY_TARGET} at TOD_SEED={seed}");
            let rig = Rig::new();
            let home = CompartmentId::of(rig.scope);
            let outside = new_scope(&rig);
            let (kernel, store) = {
                let (ports, store) = rig.worker_ports();
                let wired = Ports {
                    destination: rig.destination.clone(),
                    ..ports
                };
                (
                    Kernel::new(wired, WorkerId::mint(rig.at(), rig.draw()).unwrap()),
                    store,
                )
            };
            let observer = rig.observer();
            let refused = |want: KernelError, lease: &Lease, target: Key, payload: &[u8]| {
                let request = ChangeRequest::new(target, payload.to_vec());
                let call = || kernel.propose_change(lease, request);
                assert_refused(observer, store.records(), &rig.destination, want, call);
            };
            let payload = format!("grant mail to scope {}", stream.draw()).into_bytes();

            let task = fixture_task(&rig, rig.scope, home);
            let stale = kernel.claim(task).unwrap();
            let lease = kernel.claim(task).unwrap();
            let mailed = {
                let request = EffectRequest::new(effect("mail.out"), mail(), b"out".to_vec());
                kernel.request_effect(&lease, request).unwrap()
            };
            let unread = plain_row(
                &rig,
                RecordKind::Subject,
                outside,
                CompartmentId::of(outside),
            );
            let own = plain_row(
                &rig,
                PLAIN_KINDS[stream.index(PLAIN_KINDS.len())],
                rig.scope,
                home,
            );
            let before = |kernel: &Kernel| {
                let read = kernel.read(task, &own);
                (
                    kernel.dispatch(&lease, mailed),
                    kernel.read(task, &unread),
                    read,
                )
            };
            let answered = before(&kernel);
            assert_eq!(
                answered.0,
                Err(DENIED_PUBLISH),
                "{run}: mail stands outside the grant"
            );
            assert_eq!(answered.1, Err(DENIED_READ), "{run}");

            let event = rig.take_in(arrival(&format!("target-{}", stream.draw())));
            let mut targets: Vec<Key> = PLAIN_KINDS
                .iter()
                .map(|&kind| plain_row(&rig, kind, rig.scope, home))
                .collect();
            targets.extend([
                Key::Scope(rig.scope),
                Key::Task(task),
                Key::Event(event),
                Key::Operation(mailed),
                Key::SourceCursor(rig.source.clone()),
                Key::Scope(new_scope(&rig)),
            ]);
            stream.shuffle(&mut targets);
            for target in targets {
                refused(
                    KernelError::Denied(DenialKind::Oversight),
                    &lease,
                    target,
                    &payload,
                );
            }
            let blobs = rig.ports.ports().blob_store;
            let stored = blobs.get(home, &ContentHash::of(&payload));
            assert_eq!(stored, Ok(None), "{run}: the payload stands in no blob");
            let scope = Key::Scope(rig.scope);
            assert_eq!(
                before(&kernel),
                answered,
                "{run}: the proposer's answers stand"
            );
            refused(KernelError::LeaseLost, &stale, scope.clone(), &payload);

            let cancelled = fixture_task(&rig, rig.scope, home);
            let cancelled_lease = kernel.claim(cancelled).unwrap();
            assert_eq!(kernel.cancel_task(cancelled), Ok(()), "{run}");
            refused(
                KernelError::TaskCancelled,
                &cancelled_lease,
                scope.clone(),
                &payload,
            );
            let absent = TaskId::mint(rig.at(), rig.draw()).unwrap();
            let nowhere = Lease::new(absent, lease.token, lease.expires_at);
            refused(
                KernelError::NotFound(Key::Task(absent)),
                &nowhere,
                scope.clone(),
                &payload,
            );

            let parked = fixture_task(&rig, rig.scope, home);
            let parked_lease = kernel.claim(parked).unwrap();
            let correlation = rig.correlation();
            let deadline = rig.observer().now().unwrap().as_millis() + stream.between(1, 1_000);
            let wait = wait_on(correlation, deadline);
            let park = Step::new(vec![], vec![wait], vec![], StepEnd::Park);
            assert_eq!(kernel.commit_step(&parked_lease, park), Ok(()), "{run}");
            assert_eq!(rig.task(parked).0.state, TaskState::Waiting, "{run}");
            refused(
                KernelError::IllegalTransition,
                &parked_lease,
                scope.clone(),
                &payload,
            );
            store_at(&rig, deadline);
            let woken = kernel.settle_wait(correlation, Settlement::Timeout);
            assert_eq!(woken, Ok(SettleOutcome::Settled), "{run}");
            let running = kernel.claim(parked).unwrap();
            let oversight = KernelError::Denied(DenialKind::Oversight);
            refused(oversight, &running, scope, &payload);
        }

        const NO_SCOPE: &str = "acceptance::p6::no_verb_puts_a_scope";

        const WRITING: [&str; 16] = [
            "claim",
            "renew",
            "intake",
            "bind",
            "read",
            "request_effect",
            "dispatch",
            "record_receipt",
            "reconcile",
            "reconcile_task",
            "register_wait",
            "settle_wait",
            "commit_step",
            "cancel_task",
            "record_trace",
            "record_model_request",
        ];

        const REFUSING: [(&str, KernelError); 3] = [
            ("propose_change", KernelError::Denied(DenialKind::Oversight)),
            ("run_tool", KernelError::NotBuilt),
            ("ask_person", KernelError::NotBuilt),
        ];

        #[test]
        fn no_verb_puts_a_scope() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, NO_SCOPE);
            let run = format!("{NO_SCOPE} at TOD_SEED={seed}");
            let (rig, hooked) = Rig::over(Hooked::over);
            let home = CompartmentId::of(rig.scope);
            for _ in 0..stream.between(0, 3) {
                plain_row(
                    &rig,
                    PLAIN_KINDS[stream.index(PLAIN_KINDS.len())],
                    rig.scope,
                    home,
                );
            }
            let verb = Arc::new(Mutex::new(""));
            let commits: Arc<Mutex<Vec<Commit>>> = Arc::default();
            let (running, log) = (verb.clone(), commits.clone());
            hooked.record_commits(move |transaction: &Transaction| {
                let puts = transaction
                    .puts()
                    .iter()
                    .map(|put| put.key().kind())
                    .collect();
                locked(&log).push((*locked(&running), puts));
            });
            let label = |name: &'static str| *locked(&verb) = name;
            let task = fixture_task(&rig, rig.scope, home);
            let answers = every_verb(&rig, &rig.kernel, &rig.destination, task, &label);
            assert_every_verb(&answers, &run);
            let commits = locked(&commits).clone();
            assert_eq!(
                commits.len(),
                hooked.ran().recorded,
                "{run}: each commit is recorded"
            );

            for (name, answer) in &answers {
                let refusal = REFUSING.iter().find(|(refusing, _)| refusing == name);
                match refusal {
                    Some((_, want)) => assert_eq!(answer, &Err(want.clone()), "{run}: {name}"),
                    None => assert!(answer.is_ok(), "{run}: {name} answered {answer:?}"),
                }
            }
            for (name, _) in REFUSING {
                let wrote = commits.iter().any(|(by, _)| *by == name);
                assert!(!wrote, "{run}: {name} commits nothing");
            }
            for name in WRITING {
                let wrote = commits
                    .iter()
                    .any(|(by, puts)| *by == name && !puts.is_empty());
                assert!(wrote, "{run}: {name} commits a put at least once");
            }
            let traced = ["record_trace", "record_model_request"];
            let kept = [
                RecordKind::Task,
                RecordKind::Event,
                RecordKind::Wait,
                RecordKind::Operation,
                RecordKind::SourceCursor,
            ];
            for (name, puts) in &commits {
                assert!(
                    !puts.contains(&RecordKind::Scope),
                    "{run}: {name} put a scope"
                );
                let allowed = |kind: &RecordKind| {
                    if traced.contains(name) {
                        *kind == RecordKind::TraceEntry
                    } else {
                        kept.contains(kind)
                    }
                };
                assert!(puts.iter().all(allowed), "{run}: {name} put {puts:?}");
            }
        }

        const FLAGGED: &str = "acceptance::p6::flagged_claim_is_not_served_to_another_project";

        #[test]
        fn flagged_claim_is_not_served_to_another_project() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, FLAGGED);
            let run = format!("{FLAGGED} at TOD_SEED={seed}");
            let rig = Rig::new();
            let (root, author, reader, shared) = (
                new_scope(&rig),
                new_scope(&rig),
                new_scope(&rig),
                new_scope(&rig),
            );
            let all = [root, author, reader, shared];
            put_scope(&rig, root, None, &all);
            put_scope(&rig, author, Some(root), &all);
            put_scope(&rig, reader, Some(root), &all);
            let (reading, store) = live_kernel(&rig);
            let observer = rig.observer();
            let state = [ClaimState::Claimed, ClaimState::Disputed][stream.index(2)];
            let mut places = [
                (
                    "the author's compartment",
                    CompartmentId::of(author),
                    CompartmentId::of(reader),
                ),
                (
                    "one compartment both projects share",
                    CompartmentId::of(shared),
                    CompartmentId::of(shared),
                ),
            ];
            stream.shuffle(&mut places);

            for (what, compartment, reader_compartment) in places {
                let mut flagged = claim_of(&rig, author, compartment, true);
                flagged.state = state;
                let twin = Claim {
                    id: ClaimId::mint(rig.at(), rig.draw()).unwrap(),
                    untrusted_origin: false,
                    ..flagged.clone()
                };
                let (flagged_key, twin_key) = (Key::Claim(flagged.id), Key::Claim(twin.id));
                rig.put(Record::Claim(flagged));
                rig.put(Record::Claim(twin));
                let over = |claim: &Key, stream: &mut Stream| {
                    let mut sources = vec![claim.clone()];
                    if stream.chance() {
                        let inner = note_over(&rig, sources, author, compartment);
                        sources = vec![inner];
                    }
                    note_over(&rig, sources, reader, reader_compartment)
                };
                let flagged_note = over(&flagged_key, &mut stream);
                let twin_note = over(&twin_key, &mut stream);
                let task = fixture_task(&rig, reader, reader_compartment);
                for key in [&flagged_key, &flagged_note] {
                    let call = || reading.read(task, key);
                    assert_refused(
                        observer,
                        store.records(),
                        &rig.destination,
                        DENIED_READ,
                        call,
                    );
                }
                for key in [&twin_key, &twin_note] {
                    let served = reading.read(task, key).map(|record| record.key());
                    assert_eq!(served, Ok(key.clone()), "{run}: {what}: the twin is served");
                }
                assert!(
                    !facts(&rig, task).0,
                    "{run}: {what}: the twin exposes nothing"
                );
            }
        }

        const FOREIGN_COMPLETION: &str =
            "acceptance::p6::completion_of_another_compartment_settles_no_wait";

        #[test]
        fn completion_of_another_compartment_settles_no_wait() {
            let seed = tod_seed();
            let mut stream = Stream::new(seed, FOREIGN_COMPLETION);
            let run = format!("{FOREIGN_COMPLETION} at TOD_SEED={seed}");
            let rig = Rig::new();
            let home = CompartmentId::of(rig.scope);
            let elsewhere = new_scope(&rig);
            let away = CompartmentId::of(elsewhere);
            let far = SourceId::new("far").unwrap();
            let cursor = SourceCursor::new(far.clone(), STALE_AFTER_MS, elsewhere, away, rig.at());
            rig.put(Record::SourceCursor(cursor));
            let early = {
                let (mut ports, _) = rig.worker_ports();
                let clock = START - stream.between(1, 1_000);
                ports.clock = Arc::new(InMemoryClock::new(at(clock)));
                Kernel::new(ports, WorkerId::mint(rig.at(), rig.draw()).unwrap())
            };
            let (kernel, store) = {
                let (ports, store) = rig.worker_ports();
                let wired = Ports {
                    destination: rig.destination.clone(),
                    clock: Arc::new(InMemoryClock::new(at(START))),
                    ..ports
                };
                (
                    Kernel::new(wired, WorkerId::mint(rig.at(), rig.draw()).unwrap()),
                    store,
                )
            };
            let observer = rig.observer();
            let take_in = |kernel: &Kernel, source: &SourceId, correlation: CorrelationId| {
                let key = format!("done-{}", rig.draw());
                rig.ports
                    .intake()
                    .push(source, arrival(&key).with_correlation_id(correlation));
                let taken = kernel.intake(source, 8).unwrap();
                let [event] = taken.stored[..] else {
                    panic!("{run}: intake stored {:?}", taken.stored);
                };
                event
            };
            let quiet_bind = |event: EventId| {
                let call = || kernel.bind(event);
                let (before, commits) = (snapshot(observer), store.records().commits());
                assert_eq!(call(), Ok(None), "{run}: a foreign event binds no task");
                assert_eq!(snapshot(observer), before, "{run}");
                assert_eq!(store.records().commits(), commits, "{run}");
            };
            let not_correlated = |correlation: CorrelationId, event: EventId| {
                let call = || kernel.settle_wait(correlation, Settlement::Completion(event));
                let want = KernelError::NotCorrelated;
                assert_refused(observer, store.records(), &rig.destination, want, call);
            };

            let lease = kernel.claim(fixture_task(&rig, rig.scope, home)).unwrap();
            let open = rig.correlation();
            let deadline = rig.observer().now().unwrap().as_millis() + stream.between(1, 1_000);
            let registered = kernel.register_wait(&lease, wait_on(open, deadline));
            assert_eq!(registered, Ok(WaitState::Open), "{run}");
            let foreign = take_in(&early, &far, open);
            let stored = rig.event(foreign);
            assert_eq!(
                (stored.correlation_id, stored.compartment),
                (Some(open), away),
                "{run}"
            );
            quiet_bind(foreign);
            not_correlated(open, foreign);
            assert_eq!(rig.wait(open).state, WaitState::Open, "{run}");
            store_at(&rig, deadline);
            let timed = kernel.settle_wait(open, Settlement::Timeout);
            assert_eq!(timed, Ok(SettleOutcome::Settled), "{run}");
            quiet_bind(foreign);
            not_correlated(open, foreign);

            let both = rig.correlation();
            let foreign_too = take_in(&early, &far, both);
            let completion = take_in(&kernel, &rig.source, both);
            assert!(
                foreign_too < completion,
                "{run}: the foreign event sorts first"
            );
            let stored = rig.event(foreign_too);
            assert_eq!(
                (stored.correlation_id, stored.compartment),
                (Some(both), away),
                "{run}"
            );
            assert_eq!(rig.event(completion).compartment, home, "{run}");
            let later = rig.observer().now().unwrap().as_millis() + stream.between(1, 1_000);
            let registered = kernel.register_wait(&lease, wait_on(both, later));
            assert_eq!(
                registered,
                Ok(WaitState::Completed),
                "{run}: the home completion"
            );
            let handled = rig.event(completion);
            assert_eq!(
                (handled.status, handled.task),
                (EventStatus::Handled, Some(lease.task))
            );
            for event in [foreign, foreign_too] {
                let left = rig.event(event);
                assert_eq!(
                    (left.status, left.task),
                    (EventStatus::Pending, None),
                    "{run}"
                );
            }
            let health = kernel.intake_health(&far).unwrap();
            assert_eq!(
                health.pending, 2,
                "{run}: intake health counts both foreign events"
            );
        }
    }
}
