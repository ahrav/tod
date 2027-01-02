use std::collections::BTreeSet;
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

const GONE: [&[u8]; 2] = [b"gone", b"also gone"];

struct Lossy {
    inner: Arc<dyn BlobStore>,
    lost: Mutex<BTreeSet<ContentHash>>,
    unread: Mutex<BTreeSet<ContentHash>>,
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
        if locked(&self.unread).contains(hash) {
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
            unread: Mutex::default(),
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

    fn lose(&self, bodies: &[&[u8]]) {
        locked(&self.blobs.lost).extend(bodies.iter().map(|body| ContentHash::of(body)));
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
    let planned = lost.each_ref();
    let planned = planned.map(|one| (vec![(note(one), Expect::Absent)], 0));
    assert_eq!(*locked(&commits), planned, "each note alone in its commit");
    assert_eq!(stage.kernel.unheld_alerts(), Ok(lost.to_vec()));

    let row = stage.rig.row(&Key::Task(task));
    stage.lease_ends();
    assert_eq!(stage.passes(), [PassKind::Idle]);
    stage.blobs.put(stage.home, b"gone").unwrap();
    assert_eq!(stage.kernel.unheld_alerts(), Ok(lost[2..].to_vec()));
    stage.lease_ends();
    assert_eq!(stage.passes(), [PassKind::Idle], "one is still gone");
    assert_eq!(stage.rig.row(&Key::Task(task)), row, "no grant, no write");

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
    let unread = ContentHash::of(b"gone");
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
    let unlisted = stage.kernel.unheld_alerts();
    assert_eq!(unlisted, Err(KernelError::Unavailable));

    stage.lease_ends();
    let sound = [(); 2].map(|()| stage.task());
    for task in sound {
        stage.event(task, b"held", None);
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

/// `prepare` ends ahead of `begin_run` for an event whose payload is missing, also where the load of its row fails,
/// where `raise` fails and where its note stands.
#[test]
fn a_start_over_a_lost_payload_ends_ahead_of_its_run_s_entry_whatever_the_state_of_the_note() {
    let mut stage = Stage::new();
    let task = stage.task();
    let event = stage.event(task, b"gone", None);
    stage.lose(&GONE[..1]);
    let mut apart = stage.rig.event(event);
    apart.scope = tod_core::records::ScopeId::mint(stage.rig.at(), 99).unwrap();
    stage.rig.put(Record::Event(apart));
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
    let alert = stage.standing(task, event).alert;
    let note = stage.rig.row(&Key::Note(alert.id().unwrap()));
    let Record::Note(note) = note.into_record() else {
        panic!("a note under its key");
    };
    assert_eq!(note.compartment, stage.home, "the event's own");
    let text = stage.blobs.get(stage.home, &note.body).unwrap();
    assert_eq!(text.as_deref(), Some(alert.text().as_bytes()));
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
    stage.lose(&GONE[..1]);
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
    let bodies = [&b"gone"[..], b"held", b"also gone"];
    let events = bodies.map(|body| stage.event(task, body, None));
    let context = |stage: &mut Stage| [(); 3].map(|()| stage.worker.pass().did);
    assert_eq!(context(&mut stage)[..], finished()[..3]);
    stage.lose(&GONE);
    let missing = Some(KernelError::PayloadMissing);
    let refused = relayed(RequestKind::CommitStep, missing);
    let gone = PassKind::Ended(EndCause::PeerGone);
    assert_eq!(stage.passes(), [refused.clone(), gone, PassKind::Idle]);
    let noted = events.map(|event| stage.is_noted(task, event));
    assert_eq!(noted, [true, false, true], "one note for each lost payload");
    for _ in 0..2 {
        stage.lease_ends();
        assert_eq!(stage.passes(), [PassKind::Idle]);
    }
    assert_eq!((stage.grants(task), stage.runner.runs().len()), (1, 1));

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
    let noted: Vec<_> = (0..4 * 64).map(|_| stage.task()).collect();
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
    assert_eq!(listed, noted[..64], "the first of four full pages");
    assert_eq!(stage.worker.pass().did, PassKind::Claimed, "in one pass");
    assert_eq!(stage.grants(sound), 1);
}
