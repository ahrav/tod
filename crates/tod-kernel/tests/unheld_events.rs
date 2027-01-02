use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::compute::Compute;
use tod_core::ports::destination::Destination;
use tod_core::ports::record_store::{
    DueIndex, Expect, IndexEntry, PageLimit, Record, RecordStore, Versioned,
};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::ports::sandbox::{COMMAND_V1, Presence, ResourceHandle, Sandbox};
use tod_core::records::{
    Alert, CancelRule, CompartmentId, ContentHash, CorrelationId, Cost, DeliveryId, DeliveryKey,
    EffectKind, Event, EventId, EventKind, EventStatus, Hold, Key, Note, Operation, OperationId,
    OperationState, RunId, ScopeId, Serves, Spend, Task, TaskId, TaskState, Timestamp, TraceEntry,
    Trigger, Wait, WaitState, WorkerId,
};
use tod_core::run::RunRequest;
use tod_core::trace::{TraceLabel, run_entry_id};
use tod_core::verbs::{CallKind, LEASE_TERM_MS, RESTART_BOUND, StepEnd, call_note_id};
use tod_kernel::{
    EndCause, Kernel, KernelError, Loss, PassKind, RequestKind, RunLimits, StandingAlert, Turn,
    Worker,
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
    puts: AtomicUsize,
}

impl BlobStore for Lossy {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        self.puts.fetch_add(1, Ordering::SeqCst);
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
            puts: AtomicUsize::new(0),
        });
        (ports.record_store, ports.blob_store) = (store.clone(), blobs.clone());
        (ports.destination, ports.clock) = (rig.destination.clone(), rig.ports.ports().clock);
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

    fn alter(&self, task: TaskId, change: impl FnOnce(&mut Task)) {
        let (mut row, _) = self.rig.task(task);
        change(&mut row);
        self.rig.put(Record::Task(row));
    }

    /// A task behind `grants` grants to another worker, whose last lease ends now.
    fn granted(&self, grants: u32) -> TaskId {
        let (task, at) = (self.task(), self.rig.observer().now().unwrap());
        self.alter(task, |row| {
            (row.state, row.grants_since_step) = (TaskState::Running, grants);
            row.fencing_token = row.fencing_token.successor().unwrap();
            (row.lease_holder, row.lease_expires_at) = (WorkerId::mint(at, 8), Some(at));
        });
        task
    }

    fn noted(&self, body: &[u8]) -> TaskId {
        let task = self.granted(1);
        let event = self.event(task, body, None);
        self.rig.put(self.note(task, event));
        task
    }

    fn note(&self, task: TaskId, event: EventId) -> Record {
        let (alert, at) = (self.standing(task, event).alert, self.rig.at());
        Record::Note(alert.note(self.rig.scope, self.home, at).unwrap())
    }

    /// The checkpoint of a run whose peer went behind its first request.
    fn died(&mut self) -> TraceEntry {
        self.each_run(vec![ASKS]);
        assert_eq!(self.passes()[3], PassKind::Ended(EndCause::PeerGone));
        self.rig.trace_entries().remove(0)
    }

    /// Puts a hold of 1 for each call.
    fn hold(&self, calls: &[(RunId, u64)]) {
        let (one, at) = (Cost::from_billionths(1), self.rig.observer().now().unwrap());
        let mut spend = Spend::new(self.rig.scope, self.home, at);
        for call in calls {
            let hold = Hold::new(self.rig.correlation(), one, at);
            spend.holds.push(Hold {
                call: Some(*call),
                ..hold
            });
        }
        self.rig.put(Record::Spend(spend));
    }

    /// The settled sum and the call of each hold.
    fn spent(&self) -> (u64, Vec<(RunId, u64)>) {
        let Record::Spend(row) = self.rig.row(&Key::Spend(self.rig.scope)).into_record() else {
            panic!("the scope's spend row");
        };
        let calls = row.holds.iter().filter_map(|hold| hold.call);
        (row.settled.billionths(), calls.collect())
    }

    /// An effect of `task` that the destination holds and whose row reads `Unknown`.
    fn unknown(&self, task: TaskId) -> OperationId {
        let (kind, body) = (EffectKind::new("comment").unwrap(), b"sent");
        let id = OperationId::derive(self.home, task, Serves::Goal, &kind, &tracker());
        let (hash, scope, at) = (ContentHash::of(body), self.rig.scope, self.rig.at());
        let mut operation = Operation::new(id, task, hash, tracker(), scope, self.home, at);
        operation.state = OperationState::Unknown;
        self.rig.put(Record::Operation(operation.clone()));
        self.rig.destination.deliver(&operation, body).unwrap();
        id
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

    fn wake(&mut self) -> Vec<PassKind> {
        self.lease_ends();
        self.passes()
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
    assert_eq!(stage.kernel.unheld_alerts(), Ok(lost.to_vec()), "none yet");
    assert_eq!(stage.wake(), [PassKind::Idle]);
    stage.blobs.put(stage.home, b"gone").unwrap();
    assert_eq!(stage.kernel.unheld_alerts(), Ok(lost[2..].to_vec()));
    assert_eq!(stage.wake(), [PassKind::Idle], "one is still gone");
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
    assert_eq!(stage.wake(), not_started());
    assert!(stage.is_noted(task, event));
    assert_eq!(stage.grants(task), 2, "no note stood ahead of this grant");
    locked(&stage.blobs.unread).insert(unread);
    let line = Ok(vec![stage.standing(task, event)]);
    assert_eq!(stage.kernel.unheld_alerts(), line, "the line stays");
    let (asked, failed) = (IndexEntry::PendingEventTask, PortErrorKind::Unavailable);
    stage.store.fail_read_of(asked(task), failed);
    assert_eq!(stage.kernel.unheld_alerts(), Err(KernelError::Unavailable));
    stage.lease_ends();
    let sound = [(); 2].map(|()| stage.task());
    let held = sound.map(|task| stage.event(task, b"held", None));
    let foreign = stage.rig.row(&Key::Event(held[0]));
    let mut handled = stage.rig.event(event);
    handled.status = EventStatus::Handled;
    for row in [foreign, Versioned::new(Record::Event(handled), 1)] {
        stage.store.answer_read_of(asked(task), vec![row]);
        assert_eq!(stage.kernel.unheld_alerts(), Err(KernelError::Unavailable));
    }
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
/// stands. A failed commit leaves no note of two losses. A conflict with a peer's note of the one leaves both.
#[test]
fn a_start_over_a_lost_payload_ends_ahead_of_its_run_s_entry_whatever_the_state_of_the_note() {
    let mut stage = Stage::new();
    let task = stage.task();
    let event = stage.event(task, b"gone", None);
    let other = stage.event(task, b"also gone", None);
    stage.lose(&GONE);
    let mut apart = stage.rig.event(event);
    let [scope, away] = [99, 98].map(|draw| ScopeId::mint(stage.rig.at(), draw).unwrap());
    let away = CompartmentId::of(away);
    (apart.scope, apart.compartment) = (scope, away);
    stage.rig.put(Record::Event(apart));
    assert_eq!(stage.worker.pass().did, PassKind::Claimed);
    let made = stage.store.commit_attempts().len();
    let refused = tod_core::ports::record_store::CommitError::Unavailable;
    stage.store.refuse_attempt_after(made, refused);
    assert_eq!(stage.passes(), not_started()[1..], "an unwritten note");
    let noted = |stage: &Stage| [event, other].map(|event| stage.is_noted(task, event));
    assert_eq!(noted(&stage), [false; 2], "neither without the other");
    stage.lease_ends();
    assert_eq!(stage.worker.pass().did, PassKind::Claimed);
    let peer = peer_put(&stage.rig, stage.note(task, other));
    stage.store.before_commit(peer);
    assert_eq!(stage.passes(), not_started()[1..], "a peer's note between");
    assert_eq!(noted(&stage), [true; 2]);
    let alert = stage.standing(task, event).alert;
    let note = stage.rig.row(&Key::Note(alert.id().unwrap()));
    let Record::Note(note) = note.into_record() else {
        panic!("a note under its key");
    };
    assert_eq!((note.scope, note.compartment), (scope, away));
    let text = stage.blobs.get(away, &note.body).unwrap();
    assert_eq!(text.as_deref(), Some(alert.text().as_bytes()));
    stage.alter(task, |row| row.grants_since_step = 0);
    assert_eq!(stage.wake(), not_started(), "a standing note");
    assert_eq!(stage.rig.trace_entries(), [], "no entry of a run");
    stage.alter(task, |row| {
        (row.state, row.lease_holder) = (TaskState::Cancelled, None)
    });
    let lines = stage.kernel.unheld_alerts().unwrap();
    assert_eq!(lines.len(), 2, "half a lease shows no cancel");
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
    for (lost, fault) in [(0, 0), (1, 0), (1, 1), (1, 2), (2, 1), (2, 2)] {
        let mut stage = Stage::new();
        let task = stage.task();
        let body = |nth| if nth == lost { b"gone" } else { b"held" };
        let events = [0, 1].map(|nth| stage.event(task, body(nth), None));
        let other = Key::Event(events[usize::from(lost == 0)]);
        let unread = (stage.home, ContentHash::of(b"held"));
        stage.lose(&GONE[..1]);
        let passed = [&[PassKind::Idle][..], &not_started()][usize::from(lost == 2)].to_vec();
        for ended in [not_started(), passed] {
            match fault {
                0 => drop(locked(&stage.blobs.unread).insert(unread)),
                1 => (stage.store).fail_get_of(other.clone(), PortErrorKind::Unavailable),
                _ => stage.store.answer_absent(Some(other.clone())),
            }
            assert_eq!(stage.passes(), ended, "loss {lost}, fault {fault}");
            let noted = events.map(|event| stage.is_noted(task, event));
            assert_eq!(noted, [lost == 0, lost == 1], "{lost}, {fault}");
            stage.lease_ends();
        }
        assert_eq!(stage.runner.runs(), [], "{lost}, {fault}");
    }
}

/// `also gone` is lost behind the look that noted `gone`, and a listing that cannot read it gives it no line.
#[test]
fn a_loss_beside_a_noted_one_has_its_line_at_once_and_its_note_at_the_next_grant() {
    let mut stage = Stage::new();
    let task = stage.task();
    let bodies = [&b"also gone"[..], b"held", b"gone"];
    let [late, _, first] = bodies.map(|body| stage.event(task, body, None));
    stage.lose(&GONE[..1]);
    assert_eq!(stage.passes(), not_started());
    let [noted, later] = [first, late].map(|event| stage.standing(task, event));
    let both = [noted, StandingAlert::new(later.alert.clone(), false)];
    let lines = |stage: &Stage| stage.kernel.unheld_alerts().unwrap();
    assert_eq!(lines(&stage), both[..1]);
    stage.lose(&GONE[1..]);
    assert_eq!(lines(&stage), both, "at once");
    for (body, listed) in GONE.into_iter().zip([&both[..], &both[..1]]) {
        let unread = (stage.home, ContentHash::of(body));
        locked(&stage.blobs.unread).insert(unread);
        assert_eq!(lines(&stage), listed, "{body:?} fails to read");
        locked(&stage.blobs.unread).clear();
    }
    assert_eq!(stage.wake(), [PassKind::Idle]);
    assert_eq!(lines(&stage), both, "no grant, no note");
    stage.blobs.put(stage.home, b"gone").unwrap();
    assert_eq!(lines(&stage), [], "no noted loss");
    assert_eq!(stage.passes(), not_started());
    assert_eq!(lines(&stage), [later]);
}

/// A start settles the hold of a call that was never sent at once, and one of a call with no end at `CALL_BOUND_MS`. It
/// leaves the hold of a running task's call, and one whose checkpoint or request is not of the run that the hold names.
#[test]
fn a_noted_task_that_left_a_hold_or_an_open_effect_is_passed_by_once_a_start_has_settled_it() {
    let mut stage = Stage::new();
    let (task, beside) = (stage.task(), stage.granted(1));
    let [far, past] = [1 << 47, 1 << 48].map(Timestamp::from_millis);
    stage.alter(beside, |row| row.lease_expires_at = Some(far));
    stage.event(task, b"gone", None);
    let begun = stage.died();
    let run = begun.run;
    let [other, bent] = [7, 8].map(|draw| RunId::mint(stage.rig.at(), draw).unwrap());
    let (checkpoint, request) = (TraceLabel::Checkpoint, TraceLabel::Request);
    for (run, label, position, kind, task) in [
        (run, request, 1, request, task),
        (run, request, 3, request, beside),
        (other, checkpoint, 0, checkpoint, beside),
        (bent, checkpoint, 0, request, task),
    ] {
        let mut entry = begun.clone();
        (entry.id, entry.kind) = (run_entry_id(run, label, position), kind.kind());
        (entry.run, entry.task) = (run, task);
        stage.rig.put(Record::TraceEntry(entry));
    }
    let calls = [(run, 2), (run, 1), (other, 1), (bent, 1), (run, 3)];
    stage.hold(&calls);
    stage.lose(&GONE);
    assert_eq!(stage.wake(), not_started(), "the hold of run 1 is young");
    assert_eq!(stage.spent(), (0, calls[1..].to_vec()));
    let peer = Key::TraceEntry(run_entry_id(other, checkpoint, 0));
    stage.store.fail_get_of(peer, PortErrorKind::Unavailable);
    assert_eq!(stage.wake(), not_started(), "and now at its bound");
    assert_eq!(stage.spent(), (1, calls[2..].to_vec()));

    let id = stage.unknown(task);
    assert_eq!(stage.wake(), not_started(), "the effect is looked up");
    assert_eq!(stage.rig.operation(id).state, OperationState::Confirmed);
    assert_eq!(stage.wake(), [PassKind::Idle], "nothing is left");
    assert_eq!(stage.spent(), (1, calls[2..].to_vec()));
    let mut entries = stage.rig.trace_entries();
    entries.retain(|entry| entry.kind == checkpoint.kind() && entry.run != other);
    assert_eq!((entries.len(), stage.runner.runs().len()), (1, 1));

    let foreign = Key::Operation(stage.unknown(beside));
    let (asked, row) = (IndexEntry::OperationTask(task), stage.rig.row(&foreign));
    stage.store.answer_read_of(asked.clone(), vec![row.clone()]);
    let answer = stage.kernel.reconcile_task(task);
    assert_eq!(answer, Err(KernelError::Unavailable), "another's effect");
    assert_eq!(stage.rig.row(&foreign), row);
    stage.store.answer_read_of(asked, vec![row]);
    assert_eq!(stage.passes(), [PassKind::Idle], "and no grant for it");

    let late = stage.event(task, b"also gone", None);
    stage.unknown(task);
    stage.hold(&calls[..1]);
    (stage.rig.destination.is_deaf).store(true, Ordering::SeqCst);
    stage.rig.ports.clock().set(past);
    assert_eq!(stage.wake(), not_started(), "no answer, no id");
    assert!(stage.is_noted(task, late));
    assert_eq!(stage.spent(), (0, vec![]));
}

/// 66 of 129 losses have no note, and two commits take them.
#[test]
fn a_commit_of_notes_is_filled_with_the_missing_ones() {
    let mut stage = Stage::new();
    let task = stage.task();
    let events = [(); 129].map(|()| stage.event(task, b"gone", None));
    for event in &events[..63] {
        stage.rig.put(stage.note(task, *event));
    }
    stage.lose(&GONE[..1]);
    assert_eq!(stage.worker.pass().did, PassKind::Claimed);
    let made = stage.store.commit_attempts().len();
    assert_eq!(stage.passes(), not_started()[1..]);
    assert_eq!(stage.store.commit_attempts().len(), made + 2);
    assert_eq!(stage.kernel.unheld_alerts().unwrap().len(), 129);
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
        assert_eq!(stage.wake(), [PassKind::Idle]);
    }
    assert_eq!((stage.grants(task), stage.runner.runs().len()), (1, 1));
    locked(&stage.blobs.unread).clear();
    for body in GONE {
        stage.blobs.put(stage.home, body).unwrap();
    }
    assert_eq!(context(&mut stage)[..], finished()[..3]);
    stage.lose(&GONE);
    let planned = stage.store.commit_attempts().len();
    let row = Key::Event(events[1]);
    let before = stage.store.reads(&row);
    assert_eq!(stage.worker.pass().did, refused);
    assert_eq!(stage.store.reads(&row), before + 2, "the step and the look");
    assert_eq!(stage.store.commit_attempts().len(), planned, "no commit");
}

#[test]
fn a_full_page_of_noted_tasks_ends_no_walk() {
    let mut stage = Stage::new();
    stage.lose(&GONE[..1]);
    let noted: Vec<_> = (0..4 * 64).map(|_| stage.noted(GONE[0])).collect();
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
    stage.noted(GONE[0]);
    let ended = [(); 3 * 64 + 1].map(|()| stage.granted(RESTART_BOUND))[192];
    let event = stage.event(ended, b"held", None);
    let unread = (stage.home, ContentHash::of(b"gone"));
    locked(&stage.blobs.unread).insert(unread);
    stage.lease_ends();
    let idle = [const { PassKind::Idle }; 3];
    assert_eq!([(); 2].map(|()| stage.worker.pass().did), idle[1..]);
    let pages = stage.store.due_reads(DueIndex::ClaimableFrom);
    assert_eq!(pages, 1 + 4 + 1, "the second pass comes round");
    stage.alter(ended, |row| {
        row.state = TaskState::Cancelled;
        (row.lease_holder, row.lease_expires_at) = (None, None);
    });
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
    stage.noted(GONE[0]);
    stage.rig.observer().advance(2);
    let sound = stage.task();
    let unread = (stage.home, ContentHash::of(b"gone"));
    locked(&stage.blobs.unread).insert(unread);
    assert_eq!(stage.worker.pass().did, PassKind::Idle, "the unread task");
    stage.alter(kept, |row| row.state = TaskState::Pending);
    let run = [(); 6].map(|()| stage.worker.pass().did);
    assert_eq!([&run[0], &run[5]], [&PassKind::Claimed; 2], "{run:?}");
    assert_eq!(stage.grants(sound), 1, "behind the kept task's run");
}

#[test]
fn a_loss_holds_its_wait_while_the_wait_is_open_and_the_bytes_are_gone() {
    use WaitState::{Completed, Open, TimedOut};
    let stage = Stage::new();
    let (task, at, home) = (stage.task(), stage.rig.at(), stage.home);
    let wait = |state| {
        let (job, scope) = (stage.rig.correlation(), stage.rig.scope);
        let (trigger, rule) = (Trigger::CompletionEvent, CancelRule::WithTask);
        let mut wait = Wait::new(job, task, trigger, at, rule, scope, home, at);
        wait.state = state;
        stage.rig.put(Record::Wait(wait));
        job
    };
    let call = |state, command: &[u8]| {
        let (job, scope) = (wait(state), stage.rig.scope);
        let id = call_note_id(CallKind::Tool, job, at).unwrap();
        let body = stage.blobs.inner.put(home, command).unwrap();
        let mut note = Note::new(id, body, scope, home, at);
        note.sources = vec![Key::Wait(job)];
        stage.rig.put(Record::Note(note));
        job
    };
    let completion = |state, body| Key::Event(stage.event(task, body, Some(wait(state))));
    let handled = completion(Open, GONE[0]);
    let Key::Event(id) = handled else {
        panic!("{handled:?}")
    };
    let mut event = stage.rig.event(id);
    event.status = EventStatus::Handled;
    stage.rig.put(Record::Event(event));
    let again = call(Open, GONE[0]);
    let instance = stage.rig.ports.compute().provision(task, at).unwrap();
    let sandbox = stage.rig.ports.sandbox();
    sandbox.submit(instance, again, &[COMMAND_V1]).unwrap();
    assert_eq!(sandbox.probe(ResourceHandle::Job(again)), Presence::Live);
    stage.lose(&GONE);
    let unread = call(Open, b"unread");
    let unread = [Key::Wait(unread), completion(Open, b"unread")];
    locked(&stage.blobs.unread).insert((home, ContentHash::of(b"unread")));
    let (held, mended, ended) = (Loss::Holds(task, at), Loss::Mended, Loss::Ended);
    let stored = |state, command| Key::Wait(call(state, command));
    let alone = Key::Event(stage.event(task, GONE[0], None));
    for (what, key, answer) in [
        ("an absent command", stored(Open, GONE[0]), held),
        ("of a job that runs again", Key::Wait(again), held),
        ("of an ended call", stored(TimedOut, GONE[0]), ended),
        ("a command of other bytes", stored(Open, GONE[1]), mended),
        ("a whole command", stored(Open, b"held"), mended),
        ("a wait with no note", Key::Wait(wait(Open)), mended),
        ("an absent payload", completion(Open, GONE[0]), held),
        ("a payload of other bytes", completion(Open, GONE[1]), held),
        ("of an ended wait", completion(Completed, GONE[0]), ended),
        ("of a handled event", handled, mended),
        ("a whole payload", completion(Open, b"held"), mended),
        ("an event of no wait", alone, mended),
        ("a task's key", Key::Task(task), mended),
    ] {
        assert_eq!(stage.kernel.held_by_loss(&key), answer, "{what}");
    }
    for key in unread {
        let answer = stage.kernel.held_by_loss(&key);
        assert_eq!(answer, Loss::Unread(Some(task), Some(at)), "{key:?}");
    }
    let writes = || {
        let puts = stage.blobs.puts.load(Ordering::SeqCst);
        let commits = stage.store.commit_attempts().len();
        (commits, puts, sandbox.submitted().len())
    };
    let (job, lost) = (wait(Open), call(Open, GONE[0]));
    let note = Key::Note(call_note_id(CallKind::Tool, lost, at).unwrap());
    stage.rig.observer().advance(1);
    let [bound, unbound] = [(); 2].map(|()| stage.event(task, GONE[0], Some(job)));
    let mut row = stage.rig.event(unbound);
    row.task = None;
    let since = row.created_at;
    stage.rig.put(Record::Event(row));
    let ahead = writes();
    assert!(since > at, "each of the two is younger than its wait");
    for (key, unread, known, onset) in [
        (Key::Event(bound), Key::Wait(job), Some(task), since),
        (Key::Event(unbound), Key::Wait(job), None, since),
        (Key::Wait(lost), note, Some(task), at),
    ] {
        stage.store.fail_get_of(unread, PortErrorKind::Unavailable);
        let asked = [(); 2].map(|()| stage.kernel.held_by_loss(&key));
        let expected = [Loss::Unread(known, Some(onset)), Loss::Holds(task, onset)];
        assert_eq!(asked, expected, "{key:?}, unread and read");
    }
    assert_eq!(writes(), ahead, "the question writes and sends nothing");
}
