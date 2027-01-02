use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::destination::Destination;
use tod_core::ports::record_store::{DueIndex, Expect, IndexEntry, PageLimit, Record, RecordStore};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::records::{
    Alert, Budget, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId,
    DeliveryKey, EffectKind, Event, EventId, EventKind, EventStatus, Hold, Key, Operation,
    OperationId, OperationState, RunId, ScopeId, Serves, Spend, Task, TaskId, TaskState, Timestamp,
    TraceEntry, Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::RunRequest;
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{LEASE_TERM_MS, RESTART_BOUND, StepEnd};
use tod_kernel::{
    EndCause, Kernel, KernelError, PassKind, RequestKind, RunLimits, StandingAlert, Turn, Worker,
};

#[path = "support/script.rs"]
mod script;
mod support;

use script::{Role, Step};
use support::*;

const GONE: [&[u8]; 2] = [b"gone", b"also gone"];
const ASKS: Step = Step::Ask(RunRequest::WakeContext);

/// A lost `gone` reads absent, and each other lost body reads as other bytes.
struct Lossy {
    inner: Arc<dyn BlobStore>,
    lost: Mutex<BTreeSet<(CompartmentId, ContentHash)>>,
    unread: Mutex<BTreeSet<(CompartmentId, ContentHash)>>,
}

impl BlobStore for Lossy {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        let hash = self.inner.put(compartment, bytes)?;
        locked(&self.lost).remove(&(compartment, hash));
        Ok(hash)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        let key = (compartment, *hash);
        if locked(&self.unread).contains(&key) {
            return Err(PortError::new(PortErrorKind::Unavailable, "a failed read"));
        }
        if !locked(&self.lost).contains(&key) {
            return self.inner.get(compartment, hash);
        }
        Ok((*hash != ContentHash::of(GONE[0])).then(|| b"other bytes".to_vec()))
    }
}

struct Stage {
    rig: Rig,
    store: Arc<Hooked>,
    blobs: Arc<Lossy>,
    runner: Arc<InMemoryRunner>,
    worker: Worker,
    kernel: Kernel,
    home: CompartmentId,
}

impl Stage {
    fn new() -> Self {
        let rig = Rig::new();
        let store = Hooked::over(rig.worker_store());
        let mut ports = rig.ports.worker().ports();
        let blobs = Arc::new(Lossy {
            inner: ports.blob_store.clone(),
            lost: Mutex::default(),
            unread: Mutex::default(),
        });
        (ports.record_store, ports.blob_store) = (store.clone(), blobs.clone());
        let runner = Arc::new(InMemoryRunner::default());
        let limits = RunLimits::new(200, 600_000, PageLimit::MAX);
        let sources = vec![rig.source.clone()];
        let kernel = Kernel::new(ports.clone(), WorkerId::mint(rig.at(), 9).unwrap());
        let worker = Worker::new(ports, runner.clone(), sources, limits).unwrap();
        let home = CompartmentId::of(rig.scope);
        let stage = Self {
            rig,
            store,
            blobs,
            runner,
            worker,
            kernel,
            home,
        };
        stage.each_run(vec![ASKS, Step::Handle(StepEnd::Finish)]);
        stage
    }

    fn each_run(&self, steps: Vec<Step>) {
        let role = Role::once(steps);
        let make = move |_| script::peer(role.clone(), 0);
        self.runner.on_submit(Box::new(make));
    }

    fn task(&self) -> TaskId {
        let at = self.rig.observer().now().unwrap();
        let id = TaskId::mint(at, self.rig.draw() << 64).unwrap();
        let task = Task::new(id, Serves::Goal, self.rig.scope, self.home, at);
        self.rig.put(Record::Task(task));
        id
    }

    fn event(&self, task: TaskId, body: &[u8], job: Option<CorrelationId>) -> EventId {
        let at = self.rig.observer().now().unwrap();
        let id = EventId::mint(at, self.rig.draw() << 64).unwrap();
        let key = DeliveryKey::new(&id.to_string()).unwrap();
        let delivery = DeliveryId::new(self.rig.source.clone(), key);
        let kind = EventKind::new("build").unwrap();
        let hash = self.blobs.inner.put(self.home, body).unwrap();
        let mut event = Event::new(id, delivery, kind, hash, self.rig.scope, self.home, at);
        (event.task, event.correlation_id) = (Some(task), job);
        self.rig.put(Record::Event(event));
        id
    }

    fn lose(&self, bodies: &[&[u8]]) {
        let keys = bodies.iter().map(|body| (self.home, ContentHash::of(body)));
        locked(&self.blobs.lost).extend(keys);
    }

    /// A task behind `grants` grants to another worker, whose last lease ends now.
    fn granted(&self, grants: u32) -> TaskId {
        let (task, at) = (self.task(), self.rig.observer().now().unwrap());
        let (mut row, _) = self.rig.task(task);
        (row.state, row.grants_since_step) = (TaskState::Running, grants);
        row.fencing_token = row.fencing_token.successor().unwrap();
        (row.lease_holder, row.lease_expires_at) = (WorkerId::mint(at, 8), Some(at));
        self.rig.put(Record::Task(row));
        task
    }

    fn noted(&self) -> TaskId {
        let task = self.granted(1);
        let event = self.event(task, GONE[0], None);
        let (alert, at) = (self.standing(task, event).alert, self.rig.at());
        let note = alert.note(self.rig.scope, self.home, at).unwrap();
        self.rig.put(Record::Note(note));
        task
    }

    fn standing(&self, task: TaskId, event: EventId) -> StandingAlert {
        let onset = self.rig.event(event).created_at;
        StandingAlert::new(Alert::EventUnheld { task, onset, event }, true)
    }

    fn is_noted(&self, task: TaskId, event: EventId) -> bool {
        let id = self.standing(task, event).alert.id().unwrap();
        self.rig.observer().get(&Key::Note(id)).unwrap().is_some()
    }

    fn passes(&mut self) -> Vec<PassKind> {
        let mut passes = Vec::new();
        while passes.last() != Some(&PassKind::Idle) {
            passes.push(self.worker.pass().did);
            assert!(passes.len() <= finished().len(), "no rest: {passes:?}");
        }
        passes
    }

    fn lease_ends(&self) {
        self.rig.observer().advance(LEASE_TERM_MS + 1);
    }

    fn grants(&self, task: TaskId) -> u32 {
        self.rig.task(task).0.grants_since_step
    }
}

fn relayed(request: RequestKind, refused: Option<KernelError>) -> PassKind {
    PassKind::Relayed(Turn {
        request,
        refused,
        dispatched: false,
    })
}

fn not_started() -> Vec<PassKind> {
    let ended = PassKind::Ended(EndCause::NotStarted);
    vec![PassKind::Claimed, ended, PassKind::Idle]
}

fn finished() -> Vec<PassKind> {
    vec![
        PassKind::Claimed,
        PassKind::Started,
        relayed(RequestKind::WakeContext, None),
        PassKind::Ended(EndCause::Finished),
        PassKind::Idle,
    ]
}

#[test]
fn each_lost_payload_of_a_task_raises_its_own_note_and_the_task_is_passed_by_until_all_are_back() {
    let mut stage = Stage::new();
    let task = stage.task();
    let bodies = [&b"gone"[..], b"held", b"gone", b"also gone"];
    let events = bodies.map(|body| stage.event(task, body, None));
    stage.lose(&GONE);
    let commits = Arc::new(Mutex::new(Vec::new()));
    let seen = commits.clone();
    stage.store.record_commits(move |commit| {
        let puts = commit.puts().iter();
        let puts: Vec<_> = puts.map(|put| (put.key(), put.expect())).collect();
        if puts.iter().any(|(key, _)| matches!(key, Key::Note(_))) {
            locked(&seen).push((puts, commit.guards().len()));
        }
    });
    assert_eq!(stage.passes(), not_started());
    let lost = [0, 2, 3].map(|nth| stage.standing(task, events[nth]));
    let note = |one: &StandingAlert| Key::Note(one.alert.id().unwrap());
    let planned: Vec<_> = lost.iter().map(|one| (note(one), Expect::Absent)).collect();
    assert_eq!(*locked(&commits), [(planned, 0)], "one commit of the notes");
    assert_eq!(stage.kernel.unheld_alerts(), Ok(lost.to_vec()));

    let row = stage.rig.row(&Key::Task(task));
    let away = CompartmentId::of(ScopeId::mint(stage.rig.at(), 99).unwrap());
    stage.blobs.put(away, b"gone").unwrap();
    stage.lease_ends();
    assert_eq!(stage.passes(), [PassKind::Idle]);
    stage.blobs.put(stage.home, b"gone").unwrap();
    assert_eq!(stage.kernel.unheld_alerts(), Ok(lost[2..].to_vec()));
    stage.lease_ends();
    assert_eq!(stage.passes(), [PassKind::Idle], "one is still gone");
    assert_eq!(stage.rig.row(&Key::Task(task)), row, "no grant, no write");
    assert_eq!(locked(&commits).len(), 1, "and no note");

    stage.blobs.put(stage.home, b"also gone").unwrap();
    assert_eq!(stage.kernel.unheld_alerts(), Ok(vec![]), "each is back");
    assert_eq!(stage.passes(), finished());
}

#[test]
fn a_failed_read_of_a_payload_is_no_loss_at_the_look_and_ends_the_pass_at_the_claim() {
    let mut stage = Stage::new();
    let task = stage.task();
    let event = stage.event(task, b"gone", None);
    stage.lose(&GONE[..1]);
    let unread = (stage.home, ContentHash::of(b"gone"));
    locked(&stage.blobs.unread).insert(unread);
    assert_eq!(stage.passes(), not_started());
    assert!(!stage.is_noted(task, event), "a failed read raises no note");
    locked(&stage.blobs.unread).clear();
    stage.lease_ends();
    assert_eq!(stage.passes(), not_started());
    assert!(stage.is_noted(task, event));
    assert_eq!(stage.grants(task), 2, "no note stood ahead of this grant");

    locked(&stage.blobs.unread).insert(unread);
    let line = vec![stage.standing(task, event)];
    assert_eq!(stage.kernel.unheld_alerts(), Ok(line), "the line stays");
    let (asked, failed) = (IndexEntry::PendingEventTask, PortErrorKind::Unavailable);
    stage.store.fail_read_of(asked(task), failed);
    assert_eq!(stage.kernel.unheld_alerts(), Err(KernelError::Unavailable));

    stage.lease_ends();
    let sound = [(); 2].map(|()| stage.task());
    let held = sound.map(|task| stage.event(task, b"held", None));
    let foreign = stage.rig.row(&Key::Event(held[0]));
    stage.store.answer_read_of(asked(task), vec![foreign]);
    let unlisted = stage.kernel.unheld_alerts();
    assert_eq!(unlisted, Err(KernelError::Unavailable), "another's event");
    let listed = stage.kernel.next_work(PageLimit::MAX).unwrap().claimable;
    assert_eq!(listed[0], task, "the noted task stands first");
    stage.store.fail_read_of(asked(task), failed);
    assert_eq!(stage.passes(), [PassKind::Idle], "no claim in this pass");
    assert_eq!(stage.worker.pass().did, PassKind::Claimed);
    let reads = stage.store.page_reads();
    let asks = reads.iter().filter(|(read, _)| *read == asked(sound[0]));
    assert_eq!(asks.count(), 0, "a task with no grant is not asked");
    assert_eq!(stage.passes(), finished()[1..]);
    assert_eq!(stage.passes(), finished(), "the walk goes on behind it");
    assert_eq!(stage.grants(task), 2);
    locked(&stage.blobs.unread).clear();
    stage.blobs.put(stage.home, b"gone").unwrap();
    assert_eq!(stage.passes(), finished(), "and comes round to it");
}

/// `prepare` ends ahead of `begin_run` for an event whose payload is missing, also where `raise` fails and where its note
/// stands. A failed commit leaves no note of two losses, and the next one both.
#[test]
fn a_start_over_a_lost_payload_ends_ahead_of_its_run_s_entry_whatever_the_state_of_the_note() {
    let mut stage = Stage::new();
    let task = stage.task();
    let event = stage.event(task, b"gone", None);
    let other = stage.event(task, b"also gone", None);
    stage.lose(&GONE);
    let mut apart = stage.rig.event(event);
    let scope = ScopeId::mint(stage.rig.at(), 99).unwrap();
    apart.scope = scope;
    stage.rig.put(Record::Event(apart));
    assert_eq!(stage.worker.pass().did, PassKind::Claimed);
    let made = stage.store.commit_attempts().len();
    let refused = tod_core::ports::record_store::CommitError::Unavailable;
    stage.store.refuse_attempt_after(made, refused);
    assert_eq!(stage.passes(), not_started()[1..], "an unwritten note");
    let noted = |stage: &Stage| [event, other].map(|event| stage.is_noted(task, event));
    assert_eq!(noted(&stage), [false; 2], "neither without the other");
    stage.lease_ends();
    assert_eq!(stage.passes(), not_started());
    assert_eq!(noted(&stage), [true; 2]);
    let alert = stage.standing(task, event).alert;
    let note = stage.rig.row(&Key::Note(alert.id().unwrap()));
    let Record::Note(note) = note.into_record() else {
        panic!("a note under its key");
    };
    assert_eq!((note.scope, note.compartment), (scope, stage.home));
    let text = stage.blobs.get(stage.home, &note.body).unwrap();
    assert_eq!(text.as_deref(), Some(alert.text().as_bytes()));
    let (mut row, _) = stage.rig.task(task);
    row.grants_since_step = 0;
    stage.rig.put(Record::Task(row));
    stage.lease_ends();
    assert_eq!(stage.passes(), not_started(), "a standing note");
    assert_eq!(stage.rig.trace_entries(), [], "no entry of a run");
    let (mut torn, _) = stage.rig.task(task);
    (torn.state, torn.lease_holder) = (TaskState::Cancelled, None);
    stage.rig.put(Record::Task(torn));
    let lines = stage.kernel.unheld_alerts().map(|lines| lines.len());
    assert_eq!(lines, Ok(2), "half a lease shows no cancel");
}

#[test]
fn a_lost_completion_of_a_timed_out_wait_raises_no_note_and_stops_no_session() {
    let mut stage = Stage::new();
    let (task, job) = (stage.task(), stage.rig.correlation());
    let (at, scope) = (stage.rig.at(), stage.rig.scope);
    let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
    let mut wait = Wait::new(job, task, trigger, at, rule, scope, stage.home, at);
    wait.state = WaitState::TimedOut;
    stage.rig.put(Record::Wait(wait));
    let completion = stage.event(task, b"gone", Some(job));
    let sound = stage.event(task, b"held", None);
    stage.lose(&GONE[..1]);
    let step = tod_core::verbs::Step::new(vec![sound], vec![], vec![], StepEnd::Finish);
    stage.each_run(vec![Step::Ask(RunRequest::CommitStep(step))]);
    let mut run = finished();
    run.remove(2);
    assert_eq!(stage.passes(), run);
    assert!(!stage.is_noted(task, completion));
    assert_eq!(stage.rig.event_status(completion), EventStatus::Pending);
    assert_eq!(stage.rig.event_status(sound), EventStatus::Handled);
}

#[test]
fn a_loss_beside_an_event_that_fails_to_read_has_its_note_in_either_order() {
    for (lost, fault) in [(0, 0), (1, 0), (1, 1), (1, 2), (2, 2)] {
        let mut stage = Stage::new();
        let task = stage.task();
        let body = |nth| if nth == lost { b"gone" } else { b"held" };
        let events = [0, 1].map(|nth| stage.event(task, body(nth), None));
        let other = Key::Event(events[usize::from(lost == 0)]);
        let unread = (stage.home, ContentHash::of(b"held"));
        stage.lose(&GONE[..1]);
        match fault {
            0 => drop(locked(&stage.blobs.unread).insert(unread)),
            1 => stage.store.fail_get_of(other, PortErrorKind::Unavailable),
            _ => stage.store.answer_absent(Some(other)),
        }
        let case = format!("the loss at {lost}, the fault {fault}");
        assert_eq!(stage.passes(), not_started(), "{case}");
        let noted = events.map(|event| stage.is_noted(task, event));
        assert_eq!(noted, [lost == 0, lost == 1], "{case}");
        stage.lease_ends();
        let passed = [&[PassKind::Idle][..], &not_started()][usize::from(lost == 2)].to_vec();
        assert_eq!(stage.passes(), passed, "{case}");
        assert_eq!(stage.runner.runs(), [], "{case}");
    }
}

/// A start settles the hold of a call that was never sent at once, and one of a call with no end at `CALL_BOUND_MS`.
#[test]
fn a_noted_task_that_left_a_hold_or_an_open_effect_is_passed_by_once_a_start_has_settled_it() {
    let mut stage = Stage::new();
    let (task, scope, home) = (stage.task(), stage.rig.scope, stage.home);
    stage.event(task, b"gone", None);
    stage.each_run(vec![ASKS]);
    let begun = stage.passes();
    assert_eq!(begun[3], PassKind::Ended(EndCause::PeerGone));
    let (begun, at) = (stage.rig.trace_entries().remove(0), stage.rig.at());
    let (run, label) = (begun.run, TraceLabel::Request);
    let (id, kind) = (run_entry_id(run, label, 1), label.kind());
    stage
        .rig
        .put(Record::TraceEntry(TraceEntry { id, kind, ..begun }));
    let (mut spend, other) = (Spend::new(scope, home, at), RunId::mint(at, 7).unwrap());
    spend.holds.extend(
        [(run, 1, 1), (run, 2, 10), (other, 1, 1)].map(|(run, position, cost)| Hold {
            correlation: stage.rig.correlation(),
            amount: Cost::from_billionths(cost),
            reserved_at: stage.rig.observer().now().unwrap(),
            call: Some((run, position)),
        }),
    );
    stage.rig.put(Record::Spend(spend));
    let Record::Scope(mut capped) = stage.rig.row(&Key::Scope(scope)).into_record() else {
        panic!("the rig's scope");
    };
    capped.budget = Budget::capped_at(Cost::from_billionths(15));
    stage.rig.put(Record::Scope(capped));
    stage.lose(&GONE[..1]);
    let is_admitted = |stage: &Stage| {
        let (beside, id) = (stage.task(), stage.rig.correlation());
        let lease = stage.kernel.claim(beside).unwrap();
        let call = stage
            .kernel
            .reserve_spend(&lease, id, Cost::from_billionths(10));
        stage.kernel.cancel_task(beside).unwrap();
        call.is_ok()
    };
    assert!(!is_admitted(&stage), "a sound task's call");
    for hold in ["the hold of 1 is young", "and now at its bound"] {
        stage.lease_ends();
        assert_eq!(stage.passes(), not_started(), "{hold}");
    }
    assert!(is_admitted(&stage), "the same call");

    let (kind, body) = (EffectKind::new("comment").unwrap(), b"sent");
    let id = OperationId::derive(home, task, Serves::Goal, &kind, &tracker());
    let hash = ContentHash::of(body);
    let mut operation = Operation::new(id, task, hash, tracker(), scope, home, at);
    operation.state = OperationState::Unknown;
    stage.rig.put(Record::Operation(operation.clone()));
    stage.rig.destination.deliver(&operation, body).unwrap();
    stage.lease_ends();
    assert_eq!(stage.passes(), not_started(), "the effect is looked up");
    assert_eq!(stage.rig.operation(id).state, OperationState::Confirmed);
    stage.lease_ends();
    assert_eq!(stage.passes(), [PassKind::Idle], "nothing is left");
    let mut entries = stage.rig.trace_entries();
    entries.retain(|entry| entry.kind == TraceLabel::Checkpoint.kind());
    assert_eq!((entries.len(), stage.runner.runs().len()), (1, 1));
}

/// The case holds the finding 507.
#[test]
fn a_payload_that_goes_behind_the_look_is_noted_by_the_refused_step() {
    let mut stage = Stage::new();
    let task = stage.task();
    let bodies = [&b"held"[..], b"gone", b"also gone", b"also gone"];
    let events = bodies.map(|body| stage.event(task, body, None));
    let handled = [1, 0, 2, 1].map(|nth| events[nth]).to_vec();
    let step = tod_core::verbs::Step::new(handled, vec![], vec![], StepEnd::Finish);
    stage.each_run(vec![ASKS, Step::Ask(RunRequest::CommitStep(step))]);
    let context = |stage: &mut Stage| [(); 3].map(|()| stage.worker.pass().did);
    assert_eq!(context(&mut stage)[..], finished()[..3]);
    stage.lose(&GONE);
    let unread = (stage.home, ContentHash::of(b"held"));
    locked(&stage.blobs.unread).insert(unread);
    let missing = Some(KernelError::PayloadMissing);
    let refused = relayed(RequestKind::CommitStep, missing);
    let gone = PassKind::Ended(EndCause::PeerGone);
    assert_eq!(stage.passes(), [refused.clone(), gone, PassKind::Idle]);
    let noted = events.map(|event| stage.is_noted(task, event));
    assert_eq!(noted, [false, true, true, false], "each that it lists");
    for _ in 0..2 {
        stage.lease_ends();
        assert_eq!(stage.passes(), [PassKind::Idle]);
    }
    assert_eq!((stage.grants(task), stage.runner.runs().len()), (1, 1));

    locked(&stage.blobs.unread).clear();
    for body in GONE {
        stage.blobs.put(stage.home, body).unwrap();
    }
    assert_eq!(context(&mut stage)[..], finished()[..3]);
    stage.lose(&GONE);
    let planned = stage.store.commit_attempts().len();
    assert_eq!(stage.worker.pass().did, refused);
    let attempts = stage.store.commit_attempts().len();
    assert_eq!(attempts, planned, "a standing note plans no commit");
}

#[test]
fn a_full_page_of_noted_tasks_ends_no_walk() {
    let mut stage = Stage::new();
    stage.lose(&GONE[..1]);
    let noted: Vec<_> = (0..4 * 64).map(|_| stage.noted()).collect();
    stage.lease_ends();
    let sound = stage.task();
    let listed = stage.kernel.next_work(PageLimit::MAX).unwrap().claimable;
    assert_eq!(listed, noted[..64], "the first of four full pages");
    assert_eq!(stage.worker.pass().did, PassKind::Claimed, "in one pass");
    assert_eq!(stage.grants(sound), 1);
}

/// The pass behind the unread task comes round to it as a new walk, which drops the oldest refusals at the restart bound.
#[test]
fn a_walk_behind_an_unread_task_comes_round_as_a_new_walk() {
    let mut stage = Stage::new();
    stage.noted();
    let ended = [(); 3 * 64 + 1].map(|()| stage.granted(RESTART_BOUND))[192];
    let event = stage.event(ended, b"held", None);
    let unread = (stage.home, ContentHash::of(b"gone"));
    locked(&stage.blobs.unread).insert(unread);
    stage.lease_ends();
    let idle = [const { PassKind::Idle }; 3];
    assert_eq!([(); 2].map(|()| stage.worker.pass().did), idle[1..]);
    let pages = stage.store.due_reads(DueIndex::ClaimableFrom);
    assert_eq!(pages, 1 + 4 + 1, "the second pass comes round");
    let (mut row, _) = stage.rig.task(ended);
    (row.state, row.lease_holder, row.lease_expires_at) = (TaskState::Cancelled, None, None);
    stage.rig.put(Record::Task(row));
    assert_eq!([(); 3].map(|()| stage.worker.pass().did), idle);
    assert_eq!(stage.rig.event_status(event), EventStatus::Handled);
}

#[test]
fn a_kept_task_s_claim_leaves_the_walk_behind_an_unread_task() {
    let mut stage = Stage::new();
    let kept = stage.task();
    let (deadline, in_step) = (Timestamp::from_millis(1 << 47), true);
    let wait = Step::Wait { deadline, in_step };
    stage.each_run(vec![ASKS, wait, Step::Handle(StepEnd::Park)]);
    let parked = [(); 5].map(|()| stage.worker.pass().did);
    assert_eq!(parked[4], PassKind::Ended(EndCause::Parked));
    stage.noted();
    stage.rig.observer().advance(2);
    let sound = stage.task();
    let unread = (stage.home, ContentHash::of(b"gone"));
    locked(&stage.blobs.unread).insert(unread);
    assert_eq!(stage.worker.pass().did, PassKind::Idle, "the unread task");
    let (mut row, _) = stage.rig.task(kept);
    row.state = TaskState::Pending;
    stage.rig.put(Record::Task(row));
    let run = [(); 6].map(|()| stage.worker.pass().did);
    assert_eq!([&run[0], &run[5]], [&PassKind::Claimed; 2], "{run:?}");
    assert_eq!(stage.grants(sound), 1, "behind the kept task's run");
}
