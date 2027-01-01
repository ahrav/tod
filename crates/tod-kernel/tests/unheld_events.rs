use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::blob_store::BlobStore;
use tod_core::ports::record_store::{Expect, IndexEntry, PageLimit, Record, RecordStore};
use tod_core::ports::runner::InMemoryRunner;
use tod_core::records::{
    Alert, CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, DeliveryKey, Event,
    EventId, EventKind, EventStatus, Key, Serves, Task, TaskId, TaskState, Trigger, Wait,
    WaitState, WorkerId,
};
use tod_core::run::RunRequest;
use tod_core::verbs::{LEASE_TERM_MS, StepEnd};
use tod_kernel::{
    EndCause, Kernel, KernelError, PassKind, RequestKind, RunLimits, StandingAlert, Turn, Worker,
};

#[path = "support/script.rs"]
mod script;
mod support;

use script::{Role, Step};
use support::*;

struct Lossy {
    inner: Arc<dyn BlobStore>,
    lost: Mutex<BTreeSet<ContentHash>>,
    failing: AtomicBool,
}

impl BlobStore for Lossy {
    fn put(&self, compartment: CompartmentId, bytes: &[u8]) -> Result<ContentHash, PortError> {
        locked(&self.lost).remove(&ContentHash::of(bytes));
        self.inner.put(compartment, bytes)
    }

    fn get(
        &self,
        compartment: CompartmentId,
        hash: &ContentHash,
    ) -> Result<Option<Vec<u8>>, PortError> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(PortError::new(PortErrorKind::Unavailable, "a failed read"));
        }
        let held = self.inner.get(compartment, hash)?;
        Ok(held.filter(|_| !locked(&self.lost).contains(hash)))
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
            failing: AtomicBool::new(false),
        });
        (ports.record_store, ports.blob_store) = (store.clone(), blobs.clone());
        let runner = Arc::new(InMemoryRunner::default());
        let asks = Step::Ask(RunRequest::WakeContext);
        let role = Role::once(vec![asks, Step::Handle(StepEnd::Finish)]);
        runner.on_submit(Box::new(move |_| script::peer(role.clone(), 0)));
        let limits = RunLimits::new(200, 600_000, PageLimit::MAX);
        let sources = vec![rig.source.clone()];
        let kernel = Kernel::new(ports.clone(), WorkerId::mint(rig.at(), 9).unwrap());
        let worker = Worker::new(ports, runner.clone(), sources, limits).unwrap();
        let home = CompartmentId::of(rig.scope);
        Self {
            rig,
            store,
            blobs,
            runner,
            worker,
            kernel,
            home,
        }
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

    fn lose(&self, body: &[u8]) {
        locked(&self.blobs.lost).insert(ContentHash::of(body));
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
    let bodies = [&b"gone"[..], b"held", b"gone"];
    let events = bodies.map(|body| stage.event(task, body, None));
    stage.lose(b"gone");
    let commits = Arc::new(Mutex::new(Vec::new()));
    let seen = commits.clone();
    stage.store.record_commits(move |commit| {
        let puts = commit.puts().iter();
        let notes = puts.filter(|put| matches!(put.record(), Record::Note(_)));
        let notes: Vec<_> = notes.map(|put| (put.key(), put.expect())).collect();
        if !notes.is_empty() {
            locked(&seen).push((notes, commit.guards().len()));
        }
    });
    assert_eq!(stage.passes(), not_started());
    let noted = events.map(|event| stage.is_noted(task, event));
    assert_eq!(noted, [true, false, true], "one note for each lost payload");
    let lost = [events[0], events[2]].map(|event| stage.standing(task, event));
    let note = |one: &StandingAlert| Key::Note(one.alert.id().unwrap());
    let planned = [&lost[0], &lost[1]].map(|one| (vec![(note(one), Expect::Absent)], 0));
    assert_eq!(*locked(&commits), planned, "each note alone in its commit");
    assert_eq!(stage.kernel.unheld_alerts(), Ok(lost.to_vec()));

    let row = stage.rig.row(&Key::Task(task));
    for _ in 0..2 {
        stage.lease_ends();
        assert_eq!(stage.passes(), [PassKind::Idle]);
    }
    assert_eq!(stage.rig.row(&Key::Task(task)), row, "no grant, no write");
    assert_eq!(stage.runner.runs(), [], "no session");

    stage.blobs.put(stage.home, b"gone").unwrap();
    assert_eq!(stage.kernel.unheld_alerts(), Ok(vec![]), "each is back");
    assert_eq!(stage.passes(), finished());
    assert_eq!(locked(&commits).len(), 2, "a standing note is put once");
}

#[test]
fn a_failed_read_of_a_payload_is_no_loss_at_the_look_and_ends_the_pass_at_the_claim() {
    let mut stage = Stage::new();
    let task = stage.task();
    let event = stage.event(task, b"gone", None);
    stage.lose(b"gone");
    stage.blobs.failing.store(true, Ordering::SeqCst);
    assert_eq!(stage.passes(), not_started());
    assert!(!stage.is_noted(task, event), "a failed read raises no note");
    stage.blobs.failing.store(false, Ordering::SeqCst);
    stage.lease_ends();
    assert_eq!(stage.passes(), not_started());
    assert!(stage.is_noted(task, event));
    assert_eq!(stage.grants(task), 2, "no note stood ahead of this grant");

    stage.lease_ends();
    let sound = stage.task();
    stage.event(sound, b"held", None);
    let listed = stage.kernel.next_work(PageLimit::MAX).unwrap().claimable;
    assert_eq!(listed, [task, sound], "the noted task stands first");
    stage.blobs.failing.store(true, Ordering::SeqCst);
    assert_eq!(stage.passes(), [PassKind::Idle], "no claim in this pass");
    assert_eq!((stage.grants(task), stage.grants(sound)), (2, 0));
    let unread = stage.kernel.unheld_alerts();
    assert_eq!(unread, Err(KernelError::Unavailable));
    stage.blobs.failing.store(false, Ordering::SeqCst);
    let entry = IndexEntry::PendingEventTask(sound);
    let reads = |stage: &Stage| {
        let reads = stage.store.page_reads().into_iter();
        reads.filter(|(read, _)| *read == entry).count()
    };
    let before = reads(&stage);
    assert_eq!(stage.worker.pass().did, PassKind::Claimed);
    assert_eq!(reads(&stage), before, "a task with no grant is not asked");
    let run = [&finished()[1..], &[PassKind::Idle]].concat();
    assert_eq!(stage.passes(), run[..run.len() - 1]);
    assert_eq!(stage.rig.task(sound).0.state, TaskState::Done);
    assert_eq!(stage.grants(task), 2);
}

/// `prepare` ends ahead of `begin_run` for an event whose payload is missing, also where the load of its row fails,
/// where `raise` fails and where its note stands.
#[test]
fn a_start_over_a_lost_payload_ends_ahead_of_its_run_s_entry_whatever_the_state_of_the_note() {
    let mut stage = Stage::new();
    let task = stage.task();
    let event = stage.event(task, b"gone", None);
    stage.lose(b"gone");
    let (row, unread) = (Key::Event(event), PortErrorKind::Unavailable);
    stage.store.fail_get_of(row, unread);
    assert_eq!(stage.passes(), not_started(), "an unread event");
    stage.lease_ends();
    assert_eq!(stage.worker.pass().did, PassKind::Claimed);
    let made = stage.store.commit_attempts().len();
    let refused = tod_core::ports::record_store::CommitError::Unavailable;
    stage.store.refuse_attempt_after(made, refused);
    assert_eq!(stage.passes(), not_started()[1..], "an unwritten note");
    assert!(!stage.is_noted(task, event));
    stage.lease_ends();
    assert_eq!(stage.passes(), not_started());
    assert!(stage.is_noted(task, event));
    let (mut row, _) = stage.rig.task(task);
    row.grants_since_step = 0;
    stage.rig.put(Record::Task(row));
    stage.lease_ends();
    assert_eq!(stage.passes(), not_started(), "a standing note");
    assert_eq!(stage.rig.trace_entries(), [], "no entry of a run");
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
    stage.lose(b"gone");
    let step = tod_core::verbs::Step::new(vec![sound], vec![], vec![], StepEnd::Finish);
    let role = Role::once(vec![Step::Ask(RunRequest::CommitStep(step))]);
    let make = move |_| script::peer(role.clone(), 0);
    stage.runner.on_submit(Box::new(make));
    let mut run = finished();
    run.remove(2);
    assert_eq!(stage.passes(), run);
    assert!(!stage.is_noted(task, completion));
    assert_eq!(stage.rig.event_status(completion), EventStatus::Pending);
    assert_eq!(stage.rig.event_status(sound), EventStatus::Handled);
}

/// The case holds the finding 507.
#[test]
fn a_payload_that_goes_behind_the_look_is_noted_by_the_refused_step() {
    let mut stage = Stage::new();
    let task = stage.task();
    let event = stage.event(task, b"gone", None);
    let context = |stage: &mut Stage| [(); 3].map(|()| stage.worker.pass().did);
    assert_eq!(context(&mut stage)[..], finished()[..3]);
    stage.lose(b"gone");
    let missing = Some(KernelError::PayloadMissing);
    let refused = relayed(RequestKind::CommitStep, missing);
    let gone = PassKind::Ended(EndCause::PeerGone);
    assert_eq!(stage.passes(), [refused.clone(), gone, PassKind::Idle]);
    assert!(stage.is_noted(task, event));
    for _ in 0..2 {
        stage.lease_ends();
        assert_eq!(stage.passes(), [PassKind::Idle]);
    }
    assert_eq!((stage.grants(task), stage.runner.runs().len()), (1, 1));

    stage.blobs.put(stage.home, b"gone").unwrap();
    assert_eq!(context(&mut stage)[..], finished()[..3]);
    stage.lose(b"gone");
    let planned = stage.store.commit_attempts().len();
    assert_eq!(stage.worker.pass().did, refused);
    let attempts = stage.store.commit_attempts().len();
    assert_eq!(attempts, planned, "a standing note plans no commit");
}

#[test]
fn a_full_page_of_noted_tasks_ends_no_walk() {
    let mut stage = Stage::new();
    stage.lose(b"gone");
    let noted: Vec<_> = (0..64).map(|_| stage.task()).collect();
    for &task in &noted {
        let event = stage.event(task, b"gone", None);
        let (alert, at) = (stage.standing(task, event).alert, stage.rig.at());
        let note = alert.note(stage.rig.scope, stage.home, at).unwrap();
        stage.rig.put(Record::Note(note));
        let (mut row, _) = stage.rig.task(task);
        (row.state, row.grants_since_step) = (TaskState::Running, 1);
        row.lease_holder = Some(WorkerId::mint(at, 8).unwrap());
        row.lease_expires_at = Some(at);
        stage.rig.put(Record::Task(row));
    }
    stage.lease_ends();
    let sound = stage.task();
    let listed = stage.kernel.next_work(PageLimit::MAX).unwrap().claimable;
    assert_eq!(listed, noted, "one full page ahead of the sound task");
    assert_eq!(stage.worker.pass().did, PassKind::Claimed, "in one pass");
    assert_eq!(stage.grants(sound), 1);
    assert!(noted.iter().all(|&task| stage.grants(task) == 1));
}
