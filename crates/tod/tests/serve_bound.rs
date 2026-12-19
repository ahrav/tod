#![cfg(target_os = "linux")]

#[path = "../../tod-intake-spool/tests/support/kill.rs"]
mod kill;
#[path = "service/support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use tod::cli::Command;
use tod::operator::{self, Exit};
use tod::serve::Host;
use tod::serve::health::Status;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{self, Faults, Stepped, Stepper, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Wired};
use tod_blob_fs::FsBlobStore;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{
    CommitError, DueIndex, Guard, IndexEntry, PageLimit, PendingSummary, Put, Record, RecordKind,
    RecordStore, Transaction, Versioned,
};
use tod_core::ports::runner::{PeerMove, RunPoll, Runner, ScriptedPeer, Submitted};
use tod_core::records::{
    CancelRule, CompartmentId, ContentHash, CorrelationId, DeliveryId, Event, EventId, EventStatus,
    Key, PayloadRef, SourceId, Task, TaskId, TaskState, Timestamp, Trigger,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::trace::TraceLabel;
use tod_core::verbs::{LEASE_TERM_MS, RESTART_BOUND, Step, StepEnd, WaitRequest};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{EndCause, PassKind};
use tod_store_sqlite::SqliteStore;

use support::{Case, START, StoreClock};

fn unwired_entry(words: Vec<std::ffi::OsString>, root: &std::path::Path, host: Host) -> u8 {
    let stand_in = support::StandIn::serving(&support::keys());
    tod::serve::entry(words, root, host, support::unwired(), stand_in.program())
}

const TERM: u64 = LEASE_TERM_MS + 1;

const CALM: usize = 4;

type Switch = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    BlobLock,
    RecordLock,
    Grant(Loss),
    Submit(Answer),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    Refused,
    Unanswered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Unavailable,
    Refused,
    Duplicate,
    Marked,
}

const MARK: char = 't';

struct Gate {
    inner: Arc<dyn Runner>,
    down: Arc<AtomicBool>,
    answer: Answer,
    records: Arc<dyn RecordStore>,
}

impl Gate {
    fn marked(&self, task: TaskId) -> bool {
        let marked = |event: &Event| {
            event.task == Some(task) && event.delivery_id.key().as_str().starts_with(MARK)
        };
        support::events(&*self.records).iter().any(marked)
    }
}

impl Runner for Gate {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        if !self.down.load(Ordering::SeqCst) {
            return self.inner.submit(correlation, task);
        }
        match self.answer {
            Answer::Marked if !self.marked(task) => self.inner.submit(correlation, task),
            Answer::Unavailable | Answer::Marked => Err(PortError::new(
                PortErrorKind::Unavailable,
                "the case's runner is down",
            )),
            Answer::Refused => Err(PortError::new(
                PortErrorKind::Refused,
                "the case's runner refuses",
            )),
            Answer::Duplicate => Ok(Submitted::Duplicate),
        }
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
        self.inner.answer(run, task, seq, reply)
    }

    fn stop(&self, run: CorrelationId, task: TaskId) -> Result<(), PortError> {
        self.inner.stop(run, task)
    }
}

fn blob_file(layout: &Layout, at: CompartmentId) -> PathBuf {
    let bytes = at.scope().to_bytes();
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    layout.data().join("blobs").join(format!("{hex}.db"))
}

fn compartment(layout: &Layout, clock: &StoreClock) -> CompartmentId {
    let records = support::open_records(layout, clock);
    CompartmentId::of(support::registered(&records))
}

fn lock(file: &std::path::Path) -> (Switch, Switch) {
    let peer = Connection::open(file).expect("a second connection on the blob file");
    let peer = Arc::new(Mutex::new(peer));
    let held = Arc::clone(&peer);
    let begin: Switch = Arc::new(move || {
        let peer = held.lock().unwrap_or_else(PoisonError::into_inner);
        peer.execute_batch("BEGIN IMMEDIATE")
            .expect("the second connection takes the write lock");
    });
    let end: Switch = Arc::new(move || {
        let peer = peer.lock().unwrap_or_else(PoisonError::into_inner);
        peer.execute_batch("ROLLBACK")
            .expect("the second connection gives the write lock back");
    });
    (begin, end)
}

type Steps = Arc<Mutex<Vec<Stepped>>>;

fn taken(steps: &Steps) -> Vec<Stepped> {
    steps.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

const SPIN: usize = 4_096;

type Each = Box<dyn FnMut(usize) + Send>;

type Peers = Box<dyn Fn(TaskId) -> Box<dyn ScriptedPeer> + Send + Sync>;

struct Course {
    shape: Shape,
    from: Option<usize>,
    rounds: usize,
    calm: usize,
    each: Each,
    peers: Option<Peers>,
}

impl Course {
    fn of(shape: Shape, rounds: usize) -> Self {
        Self {
            shape,
            from: None,
            rounds,
            calm: CALM,
            each: Box::new(|_| {}),
            peers: None,
        }
    }

    fn quiet(waits: usize, each: Each) -> Self {
        Self {
            shape: Shape::BlobLock,
            from: None,
            rounds: 0,
            calm: waits,
            each,
            peers: None,
        }
    }
}

fn hooks(
    clock: &StoreClock,
    (from, rounds, calm): (Option<usize>, usize, usize),
    begin: Switch,
    end: Switch,
) -> (Wait, tod::serve::Stops, Steps) {
    let steps: Steps = Arc::default();
    let (seen, begun) = (Arc::clone(&steps), AtomicBool::new(false));
    let since = Arc::new(AtomicUsize::new(0));
    let spun = Arc::clone(&since);
    let at_claim = Arc::clone(&begin);
    let stops = support::stops(move |stop| {
        let Stop::Stepped(stepped) = stop else {
            return;
        };
        assert!(
            spun.fetch_add(1, Ordering::SeqCst) < SPIN,
            "the loop took {SPIN} steps with no wait"
        );
        let claimed = matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed);
        if claimed && from.is_none() && rounds > 0 && !begun.swap(true, Ordering::SeqCst) {
            at_claim();
        }
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(stepped.clone());
    });
    let (clock, mut waits) = (clock.clone(), 0);
    let last = from.unwrap_or(0) + rounds;
    let wait: Wait = Box::new(move |_| {
        since.store(0, Ordering::SeqCst);
        waits += 1;
        if from == Some(waits) {
            begin();
        }
        if waits == last && rounds > 0 {
            end();
        }
        clock.advance(TERM);
        if waits >= last + calm {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    (wait, stops, steps)
}

fn looped(case: &Case, clock: &StoreClock, shape: Shape, rounds: usize) -> Vec<Stepped> {
    looped_with(case, clock, shape, rounds, None)
}

fn looped_with(
    case: &Case,
    clock: &StoreClock,
    shape: Shape,
    rounds: usize,
    late: Option<(usize, &'static str)>,
) -> Vec<Stepped> {
    let layout = case.layout();
    let mut course = Course::of(shape, rounds);
    course.each = Box::new(move |waited| {
        if let Some((_, id)) = late.filter(|(at, _)| *at == waited) {
            support::append(&layout, &[id]);
        }
    });
    let (status, steps) = coursed(case, clock, course);
    assert_eq!(status, 0, "the loop's status");
    steps
}

fn record_file(layout: &Layout) -> PathBuf {
    let records = layout.data().join(tod::stores::RECORDS);
    records.join(tod_store_sqlite::FILE_NAME)
}

fn coursed(case: &Case, clock: &StoreClock, course: Course) -> (u8, Vec<Stepped>) {
    let Course {
        shape,
        from,
        rounds,
        calm,
        mut each,
        peers,
    } = course;
    let Wired {
        layout,
        mut health,
        mut opened,
        fixed,
        clock: host_clock,
        entropy,
        producer,
        ..
    } = support::wired(case, clock);
    health.write(Status::Healthy).expect("the healthy line");
    if let Some(make) = peers {
        fixed.runner.on_submit(make);
    }
    let mut runner: Arc<dyn Runner> = fixed.runner.clone();
    let mut lossy = None;
    let (begin, end) = match shape {
        Shape::Grant(loss) => {
            let down = Arc::new(AtomicBool::new(false));
            let up = Arc::clone(&down);
            lossy = Some((loss, Arc::clone(&down)));
            let begin: Switch = Arc::new(move || down.store(true, Ordering::SeqCst));
            let end: Switch = Arc::new(move || up.store(false, Ordering::SeqCst));
            (begin, end)
        }
        Shape::BlobLock => {
            let at = CompartmentId::of(support::registered(&*opened.records));
            let file = blob_file(&layout, at);
            let own = Connection::open(&file).expect("a connection for the store's handle");
            own.busy_timeout(Duration::ZERO).expect("a busy timeout");
            let blobs = FsBlobStore::open(&layout.data().join("blobs")).expect("a second handle");
            blobs.adopt(at, own).expect("the adopted connection");
            opened.blobs = Arc::new(blobs);
            lock(&file)
        }
        Shape::RecordLock => {
            let file = record_file(&layout);
            let own = Connection::open(&file).expect("a connection for the store's handle");
            own.busy_timeout(Duration::ZERO).expect("a busy timeout");
            let records = SqliteStore::from_connection(own, clock.host());
            opened.records = Arc::new(records.expect("the adopted connection"));
            lock(&file)
        }
        Shape::Submit(answer) => {
            let down = Arc::new(AtomicBool::new(false));
            let (inner, up) = (runner, Arc::clone(&down));
            runner = Arc::new(Gate {
                inner,
                down: Arc::clone(&down),
                answer,
                records: opened.records.clone(),
            });
            let begin: Switch = Arc::new(move || down.store(true, Ordering::SeqCst));
            let end: Switch = Arc::new(move || up.store(false, Ordering::SeqCst));
            (begin, end)
        }
    };
    let mut ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
    if let Some((loss, down)) = lossy {
        let inner = Arc::clone(&ports.record_store);
        ports.record_store = Arc::new(Grants { inner, down, loss });
    }
    if from == Some(0) {
        begin();
    }
    let faults = Faults::of(&opened, &producer);
    let stepper = Stepper::new(ports, runner).expect("a worker");
    let board = support::board(&stepper, &health, &opened.spool);
    let (mut wait, stops, steps) = hooks(clock, (from, rounds, calm), begin, end);
    let mut waited = 0;
    let wait: Wait = Box::new(move |period| {
        waited += 1;
        each(waited);
        wait(period)
    });
    let status = run::run(stepper, &faults, wait, &stops, &mut health, &board);
    (status, taken(&steps))
}

fn entered(case: &Case, clock: &StoreClock, rounds: usize) -> Vec<Stepped> {
    let layout = case.layout();
    let (begin, end) = lock(&blob_file(&layout, compartment(&layout, clock)));
    let (wait, stops, steps) = hooks(clock, (None, rounds, CALM), begin, end);
    let host = Host {
        store_clock: clock.host(),
        wait,
        wake: Arc::new(|| {}),
        stops,
        fns: support::fns(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: support::guarded_read(),
    };
    let status = unwired_entry(support::line(), case.root(), host);
    assert_eq!(status, 0, "the entry's status");
    taken(&steps)
}

fn set_up(name: &str, arrivals: &[&str]) -> (Case, StoreClock) {
    let (case, clock) = (Case::new(name), StoreClock::at(START));
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(unwired_entry(support::line(), case.root(), host), 0);
    support::append(&case.layout(), arrivals);
    (case, clock)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Passes {
    claimed: usize,
    not_started: usize,
    started: usize,
    finished: usize,
    idle: usize,
    paused: usize,
    unread: usize,
    other: usize,
}

fn passes(steps: &[Stepped]) -> Passes {
    let mut count = Passes::default();
    for step in steps {
        let Stepped::Passed(pass) = step else {
            count.paused += usize::from(matches!(step, Stepped::Paused(_)));
            count.unread += usize::from(matches!(step, Stepped::Unread));
            continue;
        };
        match pass.did {
            PassKind::Claimed => count.claimed += 1,
            PassKind::Ended(EndCause::NotStarted) => count.not_started += 1,
            PassKind::Started => count.started += 1,
            PassKind::Ended(EndCause::Finished) => count.finished += 1,
            PassKind::Idle => count.idle += 1,
            PassKind::Quiet | PassKind::Relayed(_) | PassKind::Ended(_) => count.other += 1,
        }
    }
    count
}

struct Held {
    tasks: Vec<Task>,
    events: Vec<Event>,
    checkpoints: BTreeMap<TaskId, Vec<ContentHash>>,
    notes: usize,
}

impl Held {
    fn read(layout: &Layout, clock: &StoreClock) -> Self {
        let records = support::open_records(layout, clock);
        let kind = TraceLabel::Checkpoint.kind();
        let mut checkpoints: BTreeMap<TaskId, Vec<ContentHash>> = BTreeMap::new();
        for row in support::rows(&records, RecordKind::TraceEntry) {
            let Record::TraceEntry(entry) = row else {
                panic!("{row:?} under a trace key")
            };
            if let (true, PayloadRef::Stored(hash)) = (entry.kind == kind, &entry.payload_ref) {
                checkpoints.entry(entry.task).or_default().push(*hash);
            }
        }
        Self {
            tasks: support::tasks(&records),
            events: support::events(&records),
            checkpoints,
            notes: support::rows(&records, RecordKind::Note).len(),
        }
    }

    fn at_bound(&self) -> usize {
        let at_bound = |task: &&Task| {
            task.state == TaskState::Running && task.grants_since_step >= RESTART_BOUND
        };
        self.tasks.iter().filter(at_bound).count()
    }

    fn done(&self) -> usize {
        let done = |task: &&Task| task.state == TaskState::Done;
        self.tasks.iter().filter(done).count()
    }

    fn handled(&self) -> usize {
        let handled = |event: &&Event| event.status == EventStatus::Handled;
        self.events.iter().filter(handled).count()
    }

    fn entries(&self) -> usize {
        self.checkpoints.values().map(Vec::len).sum()
    }

    fn hashes(&self) -> usize {
        let all: BTreeSet<&ContentHash> = self.checkpoints.values().flatten().collect();
        all.len()
    }
}

fn status(case: &Case, clock: &StoreClock) -> Vec<String> {
    let ports = support::operator_ports(&case.layout(), clock);
    let root = case.root().to_path_buf();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = operator::run(&Command::Status { root }, &ports, &mut out, &mut err);
    assert_eq!(exit, Exit::Ran, "{}", String::from_utf8_lossy(&err));
    let text = String::from_utf8(out).expect("the status prints UTF-8");
    text.lines().map(str::to_owned).collect()
}

fn alerts(lines: &[String], kind: &str) -> usize {
    let prefix = format!("alert kind={kind} ");
    lines
        .iter()
        .filter(|line| line.starts_with(&prefix))
        .count()
}

const ARRIVALS: [&str; 3] = ["a", "b", "c"];

fn row(shape: &str, rounds: usize, count: Passes, held: &Held, lines: &[String]) {
    eprintln!(
        "bound: {shape}, tasks {}, failed rounds {rounds}: claimed {}, not started {}, started {}, \
         finished {}, idle {}; at the bound {}, done {}, events handled {}, checkpoint entries {} of {} \
         hashes; status alerts: restarts {}, pending {}",
        held.tasks.len(),
        count.claimed,
        count.not_started,
        count.started,
        count.finished,
        count.idle,
        held.at_bound(),
        held.done(),
        held.handled(),
        held.entries(),
        held.hashes(),
        alerts(lines, "restarts"),
        alerts(lines, "pending"),
    );
}

fn ended_done(shape: &str, rounds: usize, count: Passes, held: &Held, lines: &[String]) {
    let tasks = held.tasks.len();
    row(shape, rounds, count, held, lines);
    assert_eq!((held.done(), held.handled()), (tasks, tasks), "{shape}");
    assert_eq!(held.at_bound(), 0, "{shape}");
    let grants = (tasks * (rounds + 1), tasks * rounds);
    assert_eq!((count.claimed, count.not_started), grants, "{shape}");
    assert_eq!((count.started, count.finished), (tasks, tasks), "{shape}");
    assert_eq!(alerts(lines, "restarts"), 0, "{lines:?}");
}

fn ended_at_the_bound(shape: &str, rounds: usize, count: Passes, held: &Held, lines: &[String]) {
    let (tasks, bound) = (held.tasks.len(), RESTART_BOUND as usize);
    row(shape, rounds, count, held, lines);
    assert_eq!((held.done(), held.handled()), (0, 0), "{shape}");
    assert_eq!(held.at_bound(), tasks, "{shape}: {:?}", held.tasks);
    let grants = (tasks * bound, tasks * bound);
    assert_eq!((count.claimed, count.not_started), grants, "{shape}");
    assert_eq!((count.started, count.finished), (0, 0), "{shape}");
    for task in &held.tasks {
        assert_eq!(task.fencing_token.get(), u64::from(RESTART_BOUND));
        let line = format!(
            "alert kind=restarts subject={} onset_ms={} recorded=yes",
            task.id,
            task.created_at.as_millis()
        );
        assert!(lines.contains(&line), "{line}: {lines:?}");
    }
    assert_eq!(alerts(lines, "restarts"), tasks, "{lines:?}");
}

#[test]
fn a_blob_lock_that_ends_inside_seven_lease_terms_leaves_each_task_done() {
    for tasks in [1, 3] {
        for rounds in 0..RESTART_BOUND as usize {
            let (case, clock) = set_up("serve-bound-inside", &ARRIVALS[..tasks]);
            let count = passes(&looped(&case, &clock, Shape::BlobLock, rounds));
            let held = Held::read(&case.layout(), &clock);
            let lines = status(&case, &clock);
            ended_done("blob lock", rounds, count, &held, &lines);
            assert_eq!(
                (held.entries(), held.hashes()),
                (tasks, tasks),
                "one entry a started run"
            );
            case.finish();
        }
    }
}

#[test]
fn a_blob_lock_through_eight_grants_leaves_each_task_at_the_bound_with_the_lock_gone() {
    for tasks in [1, 3] {
        for rounds in [RESTART_BOUND as usize, RESTART_BOUND as usize + 1] {
            let (case, clock) = set_up("serve-bound-through", &ARRIVALS[..tasks]);
            let count = passes(&looped(&case, &clock, Shape::BlobLock, rounds));
            let held = Held::read(&case.layout(), &clock);
            let lines = status(&case, &clock);
            ended_at_the_bound("blob lock", rounds, count, &held, &lines);
            assert_eq!(held.entries(), 0, "the put precedes the entry's commit");
            assert_eq!(support::status(&case.layout()).0, "healthy");
            case.finish();
        }
    }
}

fn blob_rows(case: &Case, clock: &StoreClock) -> i64 {
    let layout = case.layout();
    let file = blob_file(&layout, compartment(&layout, clock));
    let own = Connection::open(file).expect("a connection on the blob file");
    own.query_row("SELECT count(*) FROM blob", [], |row| row.get(0))
        .expect("the blob file's row count")
}

#[test]
fn a_submit_refused_through_eight_grants_leaves_eight_entries_of_one_hash() {
    for answer in [Answer::Unavailable, Answer::Refused, Answer::Duplicate] {
        let shape = format!("submit {answer:?}");
        let mut rows = Vec::new();
        for rounds in [2, 7] {
            let (case, clock) = set_up("serve-bound-submit", &ARRIVALS[..1]);
            let count = passes(&looped(&case, &clock, Shape::Submit(answer), rounds));
            let held = Held::read(&case.layout(), &clock);
            ended_done(&shape, rounds, count, &held, &status(&case, &clock));
            assert_eq!((held.entries(), held.hashes()), (rounds + 1, 1), "{shape}");
            rows.push(blob_rows(&case, &clock));
            case.finish();
        }
        eprintln!(
            "bound: {shape}: the blob file holds {} rows behind 3 checkpoint entries and {} behind 8",
            rows[0], rows[1]
        );
        assert_eq!(rows[0], rows[1], "{shape}: the entries share one blob");

        let rounds = RESTART_BOUND as usize;
        let (case, clock) = set_up("serve-bound-submit", &ARRIVALS[..1]);
        let count = passes(&looped(&case, &clock, Shape::Submit(answer), rounds));
        let held = Held::read(&case.layout(), &clock);
        ended_at_the_bound(&shape, rounds, count, &held, &status(&case, &clock));
        assert_eq!((held.entries(), held.hashes()), (rounds, 1), "{shape}");
        case.finish();
    }
}

fn cancel(case: &Case, clock: &StoreClock, task: TaskId) -> String {
    cancel_in(case.root(), &case.layout(), clock, task)
}

fn cancel_in(root: &std::path::Path, layout: &Layout, clock: &StoreClock, task: TaskId) -> String {
    let ports = support::operator_ports(layout, clock);
    let root = root.to_path_buf();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = operator::run(&Command::Cancel { root, task }, &ports, &mut out, &mut err);
    assert_eq!(exit, Exit::Ran, "{}", String::from_utf8_lossy(&err));
    String::from_utf8(out).expect("the cancel prints UTF-8")
}

#[test]
fn a_cancel_of_a_task_at_the_bound_ends_its_event_with_no_run() {
    let rounds = RESTART_BOUND as usize;
    let (case, clock) = set_up("serve-bound-cancel", &ARRIVALS[..1]);
    looped(&case, &clock, Shape::BlobLock, rounds);
    let before = Held::read(&case.layout(), &clock);
    assert_eq!(before.at_bound(), 1);
    let (task, event) = (before.tasks[0].id, before.events[0].id);
    let printed = cancel(&case, &clock, task);
    assert_eq!(printed, format!("task id={task} state=cancelled\n"));

    support::append(&case.layout(), &["a", "d"]);
    let count = passes(&looped(&case, &clock, Shape::BlobLock, 0));
    let after = Held::read(&case.layout(), &clock);
    let lines = status(&case, &clock);
    row("behind the cancel", 0, count, &after, &lines);
    let old: Vec<&Event> = after.events.iter().filter(|e| e.id == event).collect();
    let new: Vec<&Event> = after.events.iter().filter(|e| e.id != event).collect();
    eprintln!(
        "bound: behind the cancel and two appends (the cancelled task's arrival again, and a new one): \
         events {}, tasks {}, checkpoint entries of the cancelled task {}",
        after.events.len(),
        after.tasks.len(),
        after.checkpoints.get(&task).map_or(0, Vec::len),
    );
    assert_eq!((old.len(), new.len()), (1, 1), "{:?}", after.events);
    assert_eq!(old[0].status, EventStatus::Handled);
    assert_eq!(old[0].task, Some(task));
    assert_eq!(after.checkpoints.get(&task), None, "the event had no run");
    let states: BTreeMap<TaskId, TaskState> = after.tasks.iter().map(|t| (t.id, t.state)).collect();
    assert_eq!(states.get(&task), Some(&TaskState::Cancelled));
    let other = new[0].task.expect("the new event's task");
    assert_eq!(states.get(&other), Some(&TaskState::Done));
    assert_eq!(states.len(), 2, "the repeated arrival made no task");
    assert_eq!(alerts(&lines, "restarts"), 0, "{lines:?}");
    case.finish();
}

#[test]
fn an_arrival_inside_a_blob_lock_waits_in_the_spool_and_one_under_a_refusing_runner_takes_grants() {
    let bound = RESTART_BOUND as usize;
    let late = Some((4, "late"));
    let (case, clock) = set_up("serve-bound-late", &ARRIVALS[..1]);
    let count = passes(&looped_with(&case, &clock, Shape::BlobLock, bound, late));
    let held = Held::read(&case.layout(), &clock);
    let lines = status(&case, &clock);
    row(
        "blob lock, an arrival in round 4",
        bound,
        count,
        &held,
        &lines,
    );
    assert_eq!((held.tasks.len(), held.at_bound(), held.done()), (2, 1, 1));
    case.finish();

    for (rounds, at_bound, done) in [(bound, 1, 1), (bound + 4, 2, 0)] {
        let shape = Shape::Submit(Answer::Unavailable);
        let (case, clock) = set_up("serve-bound-late", &ARRIVALS[..1]);
        let count = passes(&looped_with(&case, &clock, shape, rounds, late));
        let held = Held::read(&case.layout(), &clock);
        let lines = status(&case, &clock);
        row(
            "submit Unavailable, an arrival in round 4",
            rounds,
            count,
            &held,
            &lines,
        );
        let found = (held.tasks.len(), held.at_bound(), held.done());
        assert_eq!(found, (2, at_bound, done));
        case.finish();
    }
}

fn idle_switch() -> Switch {
    Arc::new(|| {})
}

/// The unwind simulates a service crash immediately after a claim.
fn ended_behind_claim(case: &Case, clock: &StoreClock) -> bool {
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let stops = support::stops(|stop| {
            if matches!(stop, Stop::Stepped(Stepped::Passed(pass)) if pass.did == PassKind::Claimed)
            {
                std::panic::resume_unwind(Box::new("the start ends behind its claim"));
            }
        });
        let host = Host {
            store_clock: clock.host(),
            wait: support::done_at_first_wait(),
            wake: Arc::new(|| {}),
            stops,
            fns: support::fns(),
            read_deadline: tod::serve::READ_DEADLINE,
            read_wait: support::guarded_read(),
        };
        unwired_entry(support::line(), case.root(), host)
    }));
    match ended {
        Err(_) => true,
        Ok(status) => {
            assert_eq!(status, 0, "a start with no claim");
            false
        }
    }
}

fn run_to_the_end(case: &Case, clock: &StoreClock) -> Passes {
    let (wait, stops, steps) = hooks(clock, (None, 0, CALM), idle_switch(), idle_switch());
    let host = Host {
        store_clock: clock.host(),
        wait,
        wake: Arc::new(|| {}),
        stops,
        fns: support::fns(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: support::guarded_read(),
    };
    assert_eq!(unwired_entry(support::line(), case.root(), host), 0);
    passes(&taken(&steps))
}

#[test]
fn starts_a_lease_term_apart_that_end_behind_their_claim_take_one_grant_each() {
    let bound = RESTART_BOUND as usize;
    for starts in [2, 7, bound] {
        let (case, clock) = set_up("serve-bound-starts", &ARRIVALS[..1]);
        for start in 1..=starts {
            assert!(ended_behind_claim(&case, &clock), "start {start}");
            let held = Held::read(&case.layout(), &clock);
            let grants = held.tasks[0].grants_since_step as usize;
            assert_eq!(grants, start, "start {start}");
            clock.advance(TERM);
        }
        let count = run_to_the_end(&case, &clock);
        let held = Held::read(&case.layout(), &clock);
        let lines = status(&case, &clock);
        row(
            "starts that end behind the claim",
            starts,
            count,
            &held,
            &lines,
        );
        if starts < bound {
            assert_eq!((count.claimed, count.finished), (1, 1), "the last start");
            assert_eq!((held.at_bound(), held.done()), (0, 1));
            assert_eq!(alerts(&lines, "restarts"), 0, "{lines:?}");
        } else {
            assert_eq!((count.claimed, count.started), (0, 0), "the ninth start");
            assert_eq!((held.at_bound(), held.done(), held.entries()), (1, 0, 0));
            assert_eq!(alerts(&lines, "restarts"), 1, "{lines:?}");
        }
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }
}

#[test]
fn starts_inside_one_lease_term_take_one_grant_of_each_due_task_and_no_second() {
    for tasks in [1, 3] {
        let (case, clock) = set_up("serve-bound-at-once", &ARRIVALS[..tasks]);
        let mut claimed = 0;
        for _ in 0..RESTART_BOUND {
            claimed += usize::from(ended_behind_claim(&case, &clock));
            clock.advance(1);
        }
        let held = Held::read(&case.layout(), &clock);
        let grants: Vec<u32> = held.tasks.iter().map(|t| t.grants_since_step).collect();
        eprintln!(
            "bound: eight starts inside one lease term, tasks {tasks}: {claimed} starts claimed, the \
             tasks' grants {grants:?}"
        );
        assert_eq!(claimed, tasks, "one start claims each due task");
        assert_eq!(grants, vec![1; tasks]);
        clock.advance(TERM);
        let count = run_to_the_end(&case, &clock);
        let held = Held::read(&case.layout(), &clock);
        assert_eq!(
            (count.claimed, held.done(), held.at_bound()),
            (tasks, tasks, 0)
        );
        case.finish();
    }
}

#[test]
#[ignore = "each blocked put waits out the blob store's busy timeout of five seconds"]
fn the_entry_with_its_own_busy_timeout_counts_the_same_grants() {
    for rounds in [2, RESTART_BOUND as usize] {
        let (case, clock) = set_up("serve-bound-entry", &ARRIVALS[..1]);
        let begun = Instant::now();
        let count = passes(&entered(&case, &clock, rounds));
        eprintln!("bound: the entry ran {} ms", begun.elapsed().as_millis());
        let held = Held::read(&case.layout(), &clock);
        let lines = status(&case, &clock);
        if rounds < RESTART_BOUND as usize {
            ended_done("the entry under a blob lock", rounds, count, &held, &lines);
        } else {
            ended_at_the_bound("the entry under a blob lock", rounds, count, &held, &lines);
            assert_eq!(held.entries(), 0);
            assert_eq!(support::status(&case.layout()), support::gate());
        }
        case.finish();
    }
}

fn wall() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    u64::try_from(since.expect("a time past 1970").as_millis()).expect("a time in 64 bits")
}

type Timed = Arc<Mutex<Vec<(u128, String)>>>;

fn real_time(case: &Case, fault: Duration, total: Duration) -> Vec<(u128, String)> {
    let layout = case.layout();
    let at = compartment(&layout, &StoreClock::at(wall()));
    let (begin, end) = lock(&blob_file(&layout, at));
    let origin: Arc<Mutex<Option<Instant>>> = Arc::default();
    let seen: Timed = Arc::default();
    let (first, log) = (Arc::clone(&origin), Arc::clone(&seen));
    let stops = support::stops(move |stop| {
        let Stop::Stepped(Stepped::Passed(pass)) = stop else {
            return;
        };
        let mut first = first.lock().unwrap_or_else(PoisonError::into_inner);
        if pass.did == PassKind::Claimed && first.is_none() {
            *first = Some(Instant::now());
            begin();
            let (end, log, layout) = (Arc::clone(&end), Arc::clone(&log), layout.clone());
            std::thread::spawn(move || {
                std::thread::sleep(fault);
                end();
                let held = Held::read(&layout, &StoreClock::at(wall()));
                let grants: Vec<u32> = held.tasks.iter().map(|t| t.grants_since_step).collect();
                let line = format!("the lock ends with the tasks' grants at {grants:?}");
                log.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push((fault.as_millis(), line));
            });
        }
        let since = first.map_or(0, |first| first.elapsed().as_millis());
        if pass.did != PassKind::Idle {
            let line = (since, format!("{:?}", pass.did));
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line);
        }
    });
    let started = Instant::now();
    let wait: Wait = Box::new(move |period| {
        let first = *origin.lock().unwrap_or_else(PoisonError::into_inner);
        let since = first.map(|first| first.elapsed());
        std::thread::sleep(period);
        let over = since.is_some_and(|since| since >= total);
        if over || started.elapsed() >= total + Duration::from_secs(60) {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let host = Host {
        store_clock: Arc::new(|| Timestamp::from_millis(wall())),
        wait,
        wake: Arc::new(|| {}),
        stops,
        fns: support::fns(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: support::guarded_read(),
    };
    assert_eq!(unwired_entry(support::line(), case.root(), host), 0);
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    for (since, line) in &seen {
        eprintln!("bound: real time: {since} ms behind the first claim: {line}");
    }
    seen
}

#[test]
#[ignore = "runs 375 seconds on the system clock"]
fn in_real_time_a_blob_lock_of_five_minutes_leaves_the_task_at_the_bound() {
    let (case, _) = set_up("serve-bound-real-long", &ARRIVALS[..1]);
    let seen = real_time(&case, Duration::from_secs(300), Duration::from_secs(375));
    let clock = StoreClock::at(wall());
    let held = Held::read(&case.layout(), &clock);
    let lines = status(&case, &clock);
    for line in &lines {
        eprintln!("bound: real time: status: {line}");
    }
    let claims = seen.iter().filter(|(_, line)| line == "Claimed").count();
    assert_eq!(claims, RESTART_BOUND as usize, "{seen:?}");
    assert_eq!((held.at_bound(), held.done(), held.entries()), (1, 0, 0));
    assert_eq!(alerts(&lines, "restarts"), 1, "{lines:?}");
    assert_eq!(support::status(&case.layout()), support::gate());
    case.finish();
}

#[test]
#[ignore = "runs 375 seconds on the system clock"]
fn in_real_time_a_blob_lock_of_five_minutes_over_twelve_tasks_leaves_each_task_done() {
    let ids: Vec<String> = (0..12).map(|n| format!("t{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (case, _) = set_up("serve-bound-real-many", &ids);
    let seen = real_time(&case, Duration::from_secs(300), Duration::from_secs(375));
    let clock = StoreClock::at(wall());
    let held = Held::read(&case.layout(), &clock);
    let lines = status(&case, &clock);
    let claims = seen.iter().filter(|(_, line)| line == "Claimed").count();
    eprintln!("bound: real time: twelve tasks under a lock of five minutes: {claims} claims");
    assert_eq!((held.at_bound(), held.done(), held.handled()), (0, 12, 12));
    assert_eq!(alerts(&lines, "restarts"), 0, "{lines:?}");
    case.finish();
}

#[test]
#[ignore = "runs 110 seconds on the system clock"]
fn in_real_time_a_blob_lock_of_one_minute_leaves_the_task_done() {
    let (case, _) = set_up("serve-bound-real-short", &ARRIVALS[..1]);
    let seen = real_time(&case, Duration::from_secs(60), Duration::from_secs(110));
    let clock = StoreClock::at(wall());
    let held = Held::read(&case.layout(), &clock);
    let lines = status(&case, &clock);
    let claims = seen.iter().filter(|(_, line)| line == "Claimed").count();
    eprintln!("bound: real time: a lock of one minute: {claims} claims");
    assert_eq!((held.at_bound(), held.done(), held.handled()), (0, 1, 1));
    assert_eq!(alerts(&lines, "restarts"), 0, "{lines:?}");
    case.finish();
}

/// After `PassKind::Claimed`, the commit hook forces each commit attempt on the adopted connection to roll back.
fn start_with_refused_blob_commit(case: &Case, clock: &StoreClock) -> (u8, Passes) {
    let Wired {
        layout,
        mut health,
        mut opened,
        fixed,
        clock: host_clock,
        entropy,
        producer,
        ..
    } = support::wired(case, clock);
    health.write(Status::Healthy).expect("the healthy line");
    let at = CompartmentId::of(support::registered(&*opened.records));
    let mut own =
        Connection::open(blob_file(&layout, at)).expect("a connection for the store's handle");
    let armed = Arc::new(AtomicBool::new(false));
    let refuse = Arc::clone(&armed);
    own.commit_hook(Some(move || refuse.load(Ordering::SeqCst)))
        .expect("the commit hook");
    let blobs = FsBlobStore::open(&layout.data().join("blobs")).expect("a second handle");
    blobs.adopt(at, own).expect("the adopted connection");
    opened.blobs = Arc::new(blobs);
    let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
    let faults = Faults::of(&opened, &producer);
    let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
    let board = support::board(&stepper, &health, &opened.spool);
    let steps: Steps = Arc::default();
    let seen = Arc::clone(&steps);
    let stops = support::stops(move |stop| {
        let Stop::Stepped(stepped) = stop else {
            return;
        };
        if matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed) {
            armed.store(true, Ordering::SeqCst);
        }
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(stepped.clone());
    });
    let wait = support::done_at_first_wait();
    let status = run::run(stepper, &faults, wait, &stops, &mut health, &board);
    (status, passes(&taken(&steps)))
}

#[test]
fn starts_that_end_unhealthy_behind_a_refused_blob_commit_take_one_grant_each() {
    let bound = RESTART_BOUND as usize;
    for starts in [2, 7, bound] {
        let (case, clock) = set_up("serve-bound-refused", &ARRIVALS[..1]);
        for start in 1..=starts {
            let (status, count) = start_with_refused_blob_commit(&case, &clock);
            assert_eq!(status, 1, "start {start}");
            assert_eq!((count.claimed, count.not_started), (1, 1), "start {start}");
            let (word, reason) = support::status(&case.layout());
            assert_eq!(
                (word.as_str(), reason.as_str()),
                ("unhealthy", Some("stores"))
            );
            let held = Held::read(&case.layout(), &clock);
            let grants = held.tasks[0].grants_since_step as usize;
            assert_eq!(grants, start, "start {start}");
            clock.advance(TERM);
        }
        let count = run_to_the_end(&case, &clock);
        let held = Held::read(&case.layout(), &clock);
        let lines = status(&case, &clock);
        row("starts that end unhealthy", starts, count, &held, &lines);
        if starts < bound {
            assert_eq!((count.claimed, count.finished), (1, 1), "the last start");
            assert_eq!((held.at_bound(), held.done()), (0, 1));
        } else {
            assert_eq!((count.claimed, count.started), (0, 0), "the ninth start");
            assert_eq!((held.at_bound(), held.done(), held.entries()), (1, 0, 0));
            assert_eq!(alerts(&lines, "restarts"), 1, "{lines:?}");
        }
        assert_eq!(support::status(&case.layout()), support::gate());
        case.finish();
    }
    for tasks in [1, 3] {
        let (case, clock) = set_up("serve-bound-refused", &ARRIVALS[..tasks]);
        let mut ended = Vec::new();
        for _ in 0..RESTART_BOUND {
            ended.push(start_with_refused_blob_commit(&case, &clock).0);
            clock.advance(1);
        }
        let held = Held::read(&case.layout(), &clock);
        let grants: Vec<u32> = held.tasks.iter().map(|t| t.grants_since_step).collect();
        eprintln!(
            "bound: eight starts inside one lease term under a refused blob commit, tasks {tasks}: the \
             starts end at {ended:?}, the tasks' grants {grants:?}"
        );
        let unhealthy = ended.iter().filter(|status| **status == 1).count();
        assert_eq!(
            unhealthy, tasks,
            "one start ends unhealthy for each due task"
        );
        assert_eq!(grants, vec![1; tasks]);
        case.finish();
    }
}

const TEN_TERMS: u64 = 10 * LEASE_TERM_MS;

fn waits_until(clock: &StoreClock, at: u64) -> usize {
    let ahead = at.saturating_sub(clock.now());
    usize::try_from(ahead.div_ceil(TERM)).expect("a count of waits")
}

fn waits_before(steps: &[Stepped], kind: PassKind) -> Vec<usize> {
    let (mut waits, mut found) = (0, Vec::new());
    for step in steps {
        if matches!(step, Stepped::Passed(pass) if pass.did == kind) {
            found.push(waits);
        }
        waits += usize::from(step.idle());
    }
    found
}

/// One task at the restart bound behind a blob lock of eight rounds, and the store time `rest` past the expiry
/// of its eighth lease. The clock stands one round behind the lock's end.
fn stood(name: &str, rest: u64) -> (Case, StoreClock, u64) {
    let (case, clock) = set_up(name, &ARRIVALS[..1]);
    let mut course = Course::of(Shape::BlobLock, RESTART_BOUND as usize);
    course.calm = 1;
    assert_eq!(coursed(&case, &clock, course).0, 0, "the loop's status");
    let held = Held::read(&case.layout(), &clock);
    assert_eq!(held.at_bound(), 1, "{:?}", held.tasks);
    let expiry = held.tasks[0].lease_expires_at.expect("the eighth lease");
    (case, clock, expiry.as_millis() + rest)
}

struct Row {
    ended: u8,
    steps: Vec<Stepped>,
    held: Held,
    lines: Vec<String>,
    health: String,
}

impl Row {
    fn claims(&self) -> Vec<usize> {
        waits_before(&self.steps, PassKind::Claimed)
    }

    fn cancelled(&self) -> usize {
        let cancelled = |task: &&Task| task.state == TaskState::Cancelled;
        self.held.tasks.iter().filter(cancelled).count()
    }
}

fn measured(case: &Case, clock: &StoreClock, course: Course) -> Row {
    let (ended, steps) = coursed(case, clock, course);
    Row {
        ended,
        steps,
        held: Held::read(&case.layout(), clock),
        lines: status(case, clock),
        health: support::status(&case.layout()).0,
    }
}

fn told(label: &str, row: &Row) {
    let count = passes(&row.steps);
    let grants: Vec<u32> = row.held.tasks.iter().map(|t| t.grants_since_step).collect();
    let tokens: Vec<u64> = row
        .held
        .tasks
        .iter()
        .map(|t| t.fencing_token.get())
        .collect();
    eprintln!(
        "stand: {label}: the loop ended {}, health {}; claims behind waits {:?}, not started {}, started \
         {}, finished {}, idle {}, paused steps {}, unread steps {}; at the bound {}, done {}, cancelled {}, \
         events handled {}, checkpoint entries {}, notes {}; counts {grants:?}, tokens {tokens:?}; status \
         alerts: restarts {}, pending {}",
        row.ended,
        row.health,
        row.claims(),
        count.not_started,
        count.started,
        count.finished,
        count.idle,
        count.paused,
        count.unread,
        row.held.at_bound(),
        row.held.done(),
        row.cancelled(),
        row.held.handled(),
        row.held.entries(),
        row.held.notes,
        alerts(&row.lines, "restarts"),
        alerts(&row.lines, "pending"),
    );
}

fn record_lock_inside_a_stand(name: &str, rest: u64) -> (usize, Row) {
    let (case, clock, rested) = stood(name, rest);
    let due = waits_until(&clock, rested);
    let mut course = Course::of(Shape::RecordLock, 5);
    course.from = Some(due - 2);
    let row = measured(&case, &clock, course);
    let label = format!(
        "a record lock from wait {} to wait {}, {rest} ms past the eighth lease behind wait {due}",
        due - 2,
        due + 3
    );
    told(&label, &row);
    case.finish();
    (due + 3, row)
}

fn paused_inside_a_stand(name: &str, rest: u64, lift: isize) -> (usize, usize, Row) {
    let (case, clock, rested) = stood(name, rest);
    let due = waits_until(&clock, rested);
    let lift = due
        .checked_add_signed(lift)
        .expect("the wait of the resume");
    let (layout, at) = (case.layout(), clock.clone());
    let each: Each = Box::new(move |wait| {
        if wait == 1 {
            support::pause(&layout, &at);
        }
        if wait == lift {
            support::resume(&layout, &at);
        }
    });
    let row = measured(&case, &clock, Course::quiet(due.max(lift) + CALM, each));
    let label = format!(
        "a pause at wait 1 and a resume at wait {lift}, {rest} ms past the eighth lease behind wait {due}"
    );
    told(&label, &row);
    case.finish();
    (due, lift, row)
}

fn cancelled_inside_a_stand(name: &str, rest: u64) -> (usize, Row) {
    let (case, clock, rested) = stood(name, rest);
    let due = waits_until(&clock, rested);
    let task = Held::read(&case.layout(), &clock).tasks[0].id;
    let (root, at) = (case.root().to_path_buf(), clock.clone());
    let each: Each = Box::new(move |wait| {
        if wait == 2 {
            let layout = Layout::new(&root).expect("the case root resolves");
            let printed = cancel_in(&root, &layout, &at, task);
            assert_eq!(printed, format!("task id={task} state=cancelled\n"));
        }
    });
    let row = measured(&case, &clock, Course::quiet(due + CALM, each));
    let label = format!("a cancel at wait 2, {rest} ms past the eighth lease behind wait {due}");
    told(&label, &row);
    case.finish();
    (due, row)
}

fn rested(row: &Row, at: usize, grants: u64) {
    assert_eq!((row.ended, row.health.as_str()), (0, "healthy"));
    assert_eq!(row.claims(), vec![at]);
    assert_eq!((row.held.at_bound(), row.held.done()), (0, 1));
    assert_eq!(
        row.held.tasks[0].fencing_token.get(),
        u64::from(RESTART_BOUND) + grants
    );
    assert_eq!(alerts(&row.lines, "restarts"), 0, "{:?}", row.lines);
}

#[test]
fn a_record_lock_across_a_rests_end_holds_the_claim_to_the_locks_end() {
    let (freed, row) = record_lock_inside_a_stand("serve-stand-records", TEN_TERMS);
    rested(&row, freed, 1);
}

#[test]
fn a_pause_inside_a_rest_holds_the_claim_to_the_later_of_the_rests_end_and_the_resume() {
    for lift in [-2, 3] {
        let (due, lift, row) = paused_inside_a_stand("serve-stand-paused", TEN_TERMS, lift);
        rested(&row, due.max(lift), 1);
        assert_eq!(passes(&row.steps).paused, lift - 1);
    }
}

#[test]
fn a_cancel_inside_a_stand_ends_the_stand() {
    let (_, row) = cancelled_inside_a_stand("serve-stand-cancelled", TEN_TERMS);
    assert_eq!((row.ended, row.health.as_str()), (0, "healthy"));
    assert_eq!(row.claims(), Vec::<usize>::new());
    let ended = (row.cancelled(), row.held.handled(), row.held.entries());
    assert_eq!(ended, (1, 1, 0), "the event had no run");
    assert_eq!(alerts(&row.lines, "restarts"), 0, "{:?}", row.lines);
}

const TEST: &str = "child";
const TOKEN: &str = "@tod-kill ";
const CLAIMED: &str = "at claimed";

/// The role `claimed <millis>` starts the service on the case's root with the store's clock at `<millis>`. It
/// reports `at claimed` and blocks at its first claim, and reports `ended <status>` where the entry returns.
#[test]
fn child() {
    let Some(role) = kill::role() else {
        return;
    };
    let at = role.strip_prefix("claimed ").expect("a claim role");
    let clock = StoreClock::at(at.parse().expect("the store clock's time"));
    let stops = support::stops(|stop| {
        if matches!(stop, Stop::Stepped(Stepped::Passed(pass)) if pass.did == PassKind::Claimed) {
            kill::report(CLAIMED);
            kill::block();
        }
    });
    let host = Host {
        store_clock: clock.host(),
        wait: support::done_at_first_wait(),
        wake: Arc::new(|| {}),
        stops,
        fns: support::fns(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: support::guarded_read(),
    };
    let (references, client) = support::given();
    let status = tod::serve::entry(support::line(), &kill::dir(), host, references, &client);
    kill::report(&format!("ended {status}"));
}

/// One start of the service in a child process at the clock's time. A child that reports its claim is ended by
/// SIGKILL and the answer is `true`; a child whose entry returns 0 with no claim answers `false`.
fn killed_behind_claim(case: &Case, clock: &StoreClock) -> bool {
    let exe = std::env::current_exe().expect("the test binary's path");
    let role = format!("claimed {}", clock.now());
    let mut command = Process::new(exe);
    command
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", &role)
        .env("TOD_KILL_DIR", case.root())
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let stand_in = support::StandIn::serving(&support::keys());
    support::give(&mut command, &stand_in, &support::unwired());
    let mut child = support::Child::start(command, &role);
    let line = child.line(support::OUT, TOKEN);
    if line == format!("{TOKEN}{CLAIMED}") {
        let ran = child.kill();
        assert_eq!(ran.status.signal(), Some(9), "SIGKILL ended the child");
        return true;
    }
    assert_eq!(line, format!("{TOKEN}ended 0"), "a start with no claim");
    assert!(child.ended().status.success(), "the child's status");
    false
}

/// Eight starts a lease term apart, each killed behind its claim, then `terms` further starts a lease term
/// apart. The answer lists, for each further start, whether it claimed and was killed.
fn killed_at_eight_starts(name: &str, terms: usize) -> (Case, StoreClock, Vec<bool>) {
    let (case, clock) = set_up(name, &ARRIVALS[..1]);
    for start in 1..=RESTART_BOUND {
        assert!(killed_behind_claim(&case, &clock), "start {start}");
        let held = Held::read(&case.layout(), &clock);
        assert_eq!(held.tasks[0].grants_since_step, start, "start {start}");
        clock.advance(TERM);
    }
    let mut later = Vec::new();
    for _ in 0..terms {
        later.push(killed_behind_claim(&case, &clock));
        clock.advance(TERM);
    }
    (case, clock, later)
}

#[test]
fn a_kill_behind_the_claim_of_each_of_eight_starts_rests_the_task_ten_lease_terms() {
    let (case, clock, later) = killed_at_eight_starts("serve-stand-killed", 12);
    let held = Held::read(&case.layout(), &clock);
    let lines = status(&case, &clock);
    let task = &held.tasks[0];
    eprintln!(
        "stand: eight starts killed behind their claim, then 12 starts a lease term apart: claims of \
         the 12 {:?}; the count {}, token {}, checkpoint entries {}, notes {}; status alerts: restarts {}",
        later,
        task.grants_since_step,
        task.fencing_token.get(),
        held.entries(),
        held.notes,
        alerts(&lines, "restarts"),
    );
    let mut claimed = vec![false; 12];
    claimed[10] = true;
    assert_eq!(later, claimed);
    assert_eq!((held.at_bound(), held.done(), held.entries()), (1, 0, 0));
    assert_eq!(task.grants_since_step, RESTART_BOUND + 1);
    assert_eq!(task.fencing_token.get(), u64::from(RESTART_BOUND) + 1);
    assert_eq!(alerts(&lines, "restarts"), 1, "{lines:?}");
    case.finish();
}

const DAY: usize = 2_880;

fn a_day_under(name: &str, shape: Shape) -> Row {
    let (case, clock) = set_up(name, &ARRIVALS[..1]);
    let mut course = Course::of(shape, DAY);
    course.calm = 0;
    let begun = Instant::now();
    let row = measured(&case, &clock, course);
    let label = format!(
        "{shape:?} through {DAY} lease terms ({} ms on the made clock, {} ms to run), the blob file \
         at {} rows",
        DAY as u64 * TERM,
        begun.elapsed().as_millis(),
        blob_rows(&case, &clock)
    );
    told(&label, &row);
    case.finish();
    row
}

const DAY_CLAIMS: [usize; 21] = [
    0, 1, 2, 3, 4, 5, 6, 7, 18, 29, 50, 91, 172, 333, 654, 975, 1296, 1617, 1938, 2259, 2580,
];

#[test]
fn a_fault_that_stands_a_day_takes_twenty_one_claims() {
    for (shape, entries) in [
        (Shape::BlobLock, 0),
        (Shape::Submit(Answer::Unavailable), DAY_CLAIMS.len()),
    ] {
        let row = a_day_under("serve-stand-day", shape);
        assert_eq!((row.ended, row.health.as_str()), (0, "healthy"));
        assert_eq!(row.claims(), DAY_CLAIMS, "{shape:?}");
        let count = passes(&row.steps);
        assert_eq!(
            (count.not_started, count.started),
            (DAY_CLAIMS.len(), 0),
            "{shape:?}"
        );
        let ended = (row.held.at_bound(), row.held.done(), row.held.entries());
        assert_eq!(ended, (1, 0, entries), "{shape:?}");
        assert_eq!(alerts(&row.lines, "restarts"), 1, "{:?}", row.lines);
    }
}

struct Grants {
    inner: Arc<dyn RecordStore>,
    down: Arc<AtomicBool>,
    loss: Loss,
}

/// A grant is the one commit of the worker's handle that puts a leased `Running` task under no fence.
fn grants(transaction: &Transaction) -> bool {
    let fence = |guard: &Guard| matches!(guard, Guard::Fence(..));
    let leased = |put: &Put| {
        matches!(put.record(), Record::Task(task)
            if task.lease_holder.is_some() && task.state == TaskState::Running)
    };
    !transaction.guards().iter().any(fence) && transaction.puts().iter().any(leased)
}

impl RecordStore for Grants {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.inner.scan(kind)
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner
            .pending_events_by_correlation(correlation, after, limit)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.open_waits_of_task(task, after, limit)
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_with(entry, after, limit)
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.inner.records_due(index, through, after, limit)
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        if !self.down.load(Ordering::SeqCst) || !grants(&transaction) {
            return self.inner.commit(transaction);
        }
        if self.loss == Loss::Unanswered {
            self.inner.commit(transaction)?;
        }
        Err(CommitError::Unavailable)
    }
}

fn grants_lost_from_the_start(name: &str, loss: Loss, rounds: usize, calm: usize) -> Row {
    let (case, clock) = set_up(name, &ARRIVALS[..1]);
    let mut course = Course::of(Shape::Grant(loss), rounds);
    course.from = Some(0);
    course.calm = calm;
    let row = measured(&case, &clock, course);
    told(&format!("each grant {loss:?} through wait {rounds}"), &row);
    case.finish();
    row
}

fn grants_lost_inside_a_stand(name: &str, loss: Loss, rest: u64) -> (usize, Row) {
    let (case, clock, rested) = stood(name, rest);
    let due = waits_until(&clock, rested);
    let mut course = Course::of(Shape::Grant(loss), 3);
    course.from = Some(due - 1);
    course.calm = usize::try_from(rest / LEASE_TERM_MS).expect("lease terms") + CALM;
    let row = measured(&case, &clock, course);
    let label = format!(
        "each grant {loss:?} from wait {} to wait {}, {rest} ms past the eighth lease behind wait {due}",
        due - 1,
        due + 2
    );
    told(&label, &row);
    case.finish();
    (due, row)
}

#[test]
fn a_grant_the_record_store_refuses_spends_no_grant() {
    let rounds = RESTART_BOUND as usize + 4;
    let row = grants_lost_from_the_start("serve-stand-refused", Loss::Refused, rounds, CALM);
    assert_eq!((row.ended, row.health.as_str()), (0, "healthy"));
    assert_eq!(row.claims(), vec![rounds]);
    assert_eq!((row.held.at_bound(), row.held.done()), (0, 1));
    assert_eq!(row.held.tasks[0].fencing_token.get(), 1);
}

#[test]
fn a_grant_whose_answer_is_lost_spends_a_grant_and_eight_leave_the_task_at_the_bound() {
    let bound = RESTART_BOUND as usize;
    let row =
        grants_lost_from_the_start("serve-stand-unanswered", Loss::Unanswered, bound - 1, CALM);
    assert_eq!(row.claims(), vec![bound - 1]);
    assert_eq!((row.held.at_bound(), row.held.done()), (0, 1));
    assert_eq!(
        row.held.tasks[0].fencing_token.get(),
        u64::from(RESTART_BOUND)
    );

    let row = grants_lost_from_the_start("serve-stand-unanswered", Loss::Unanswered, bound, CALM);
    assert_eq!((row.ended, row.health.as_str()), (0, "healthy"));
    assert_eq!(row.claims(), Vec::<usize>::new(), "the worker saw no claim");
    let count = passes(&row.steps);
    assert_eq!((count.not_started, count.started), (0, 0));
    let ended = (row.held.at_bound(), row.held.done(), row.held.entries());
    assert_eq!(ended, (1, 0, 0));
    assert_eq!(
        row.held.tasks[0].fencing_token.get(),
        u64::from(RESTART_BOUND)
    );
    assert_eq!(alerts(&row.lines, "restarts"), 1, "{:?}", row.lines);
}

#[test]
fn a_grant_lost_at_a_rests_end_comes_at_the_faults_end_or_behind_one_more_rest() {
    let (due, row) = grants_lost_inside_a_stand("serve-stand-lost", Loss::Refused, TEN_TERMS);
    rested(&row, due + 2, 1);
    let (due, row) = grants_lost_inside_a_stand("serve-stand-lost", Loss::Unanswered, TEN_TERMS);
    rested(&row, due + 11, 2);
}

/// Two workers of distinct ids step over one root, each to its first idle step in every round, and the worker
/// that steps first alternates. A blob lock begins at the first claim and ends behind `rounds` rounds; the
/// course runs `calm` rounds more. The answer holds each worker's steps.
fn two_workers(case: &Case, clock: &StoreClock, rounds: usize, calm: usize) -> [Vec<Stepped>; 2] {
    let Wired {
        layout,
        mut opened,
        fixed,
        clock: host_clock,
        entropy,
        ..
    } = support::wired(case, clock);
    let at = CompartmentId::of(support::registered(&*opened.records));
    let file = blob_file(&layout, at);
    let own = Connection::open(&file).expect("a connection for the store's handle");
    own.busy_timeout(Duration::ZERO).expect("a busy timeout");
    let blobs = FsBlobStore::open(&layout.data().join("blobs")).expect("a second handle");
    blobs.adopt(at, own).expect("the adopted connection");
    opened.blobs = Arc::new(blobs);
    let (begin, end) = lock(&file);
    let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
    let mut workers = [
        Stepper::new(ports.clone(), fixed.runner.clone()).expect("a worker"),
        Stepper::new(ports, fixed.runner.clone()).expect("a second worker"),
    ];
    let mut seen = [Vec::new(), Vec::new()];
    let mut begun = false;
    for round in 0..rounds + calm {
        for turn in 0..2 {
            let at = (round + turn) % 2;
            for spun in 0.. {
                assert!(spun < SPIN, "a worker took {SPIN} steps with no idle step");
                let stepped = workers[at].step();
                let claimed =
                    matches!(&stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed);
                if claimed && rounds > 0 && !std::mem::replace(&mut begun, true) {
                    begin();
                }
                let idle = stepped.idle();
                seen[at].push(stepped);
                if idle {
                    break;
                }
            }
        }
        if round + 1 == rounds {
            end();
        }
        clock.advance(TERM);
    }
    seen
}

fn two_workers_under_a_blob_lock(
    name: &str,
    rounds: usize,
    calm: usize,
) -> ([Vec<usize>; 2], Held) {
    let (case, clock) = set_up(name, &ARRIVALS[..1]);
    let [first, second] = two_workers(&case, &clock, rounds, calm);
    let claims = [
        waits_before(&first, PassKind::Claimed),
        waits_before(&second, PassKind::Claimed),
    ];
    let held = Held::read(&case.layout(), &clock);
    let lines = status(&case, &clock);
    eprintln!(
        "stand: two workers, a blob lock of {rounds} rounds and {calm} rounds more: the first worker \
         claims in its rounds {:?}, the second in its rounds {:?}; at the bound {}, done {}, the count {}, \
         token {}, checkpoint entries {}; status alerts: restarts {}",
        claims[0],
        claims[1],
        held.at_bound(),
        held.done(),
        held.tasks[0].grants_since_step,
        held.tasks[0].fencing_token.get(),
        held.entries(),
        alerts(&lines, "restarts"),
    );
    case.finish();
    (claims, held)
}

#[test]
fn two_workers_under_a_blob_lock_take_one_grant_a_lease_term_and_one_behind_the_rest() {
    let bound = RESTART_BOUND as usize;
    let (claims, held) = two_workers_under_a_blob_lock("serve-stand-two", bound - 1, CALM);
    assert_eq!(claims[0].len() + claims[1].len(), bound, "{claims:?}");
    assert_eq!((held.at_bound(), held.done()), (0, 1));

    let (claims, held) = two_workers_under_a_blob_lock("serve-stand-two", bound, 3 * CALM);
    assert_eq!(claims, [vec![0, 2, 4, 6, 18], vec![1, 3, 5, 7]]);
    assert_eq!((held.at_bound(), held.done(), held.entries()), (0, 1, 1));
    assert_eq!(
        held.tasks[0].fencing_token.get(),
        u64::from(RESTART_BOUND) + 1
    );
}

/// The runner returns `Unavailable` on submit for `RESTART_BOUND` rounds, leaving all `stood` tasks at the
/// restart bound.
fn stood_tasks(name: &str, stood: usize) -> (Case, StoreClock) {
    let (case, clock) = set_up(name, &[]);
    stand(&case, &clock, stood);
    (case, clock)
}

fn stand(case: &Case, clock: &StoreClock, stood: usize) {
    let ids: Vec<String> = (0..stood).map(|n| format!("t{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    support::append(&case.layout(), &ids);
    let mut course = Course::of(Shape::Submit(Answer::Unavailable), RESTART_BOUND as usize);
    course.calm = 1;
    assert_eq!(coursed(case, clock, course).0, 0, "the loop's status");
    let held = Held::read(&case.layout(), clock);
    assert_eq!(held.at_bound(), stood, "each task stands at the bound");
}

fn by_wait(claims: &[usize]) -> BTreeMap<usize, usize> {
    let mut counted: BTreeMap<usize, usize> = BTreeMap::new();
    for wait in claims {
        *counted.entry(*wait).or_default() += 1;
    }
    counted
}

/// Four tasks arrive after all `stood` tasks reach the restart bound. The measured loop runs for `waits`
/// waits. The returned map counts claims by the wait they follow.
fn arrivals_behind_stood_tasks(stood: usize, waits: usize) -> (BTreeMap<usize, usize>, Row) {
    let (case, clock) = stood_tasks("serve-stand-behind", stood);
    support::append(&case.layout(), &["n0", "n1", "n2", "n3"]);
    let row = measured(&case, &clock, Course::quiet(waits, Box::new(|_| {})));
    let by_wait = by_wait(&row.claims());
    let count = passes(&row.steps);
    eprintln!(
        "stand: {stood} tasks at the bound, then four arrivals and {waits} rounds: claims by wait \
         {by_wait:?}; started {}, finished {}, idle {}; at the bound {}, done {}",
        count.started,
        count.finished,
        count.idle,
        row.held.at_bound(),
        row.held.done(),
    );
    case.finish();
    (by_wait, row)
}

#[test]
fn a_batch_behind_one_or_two_pages_of_resting_tasks_is_claimed_whole_one_idle_wait_a_page() {
    let page = tod::serve::run::PAGE.get();
    let (claims, row) = arrivals_behind_stood_tasks(page - 1, 4);
    assert_eq!(claims, BTreeMap::from([(0, 4)]), "below a page, one round");
    assert_eq!((row.held.at_bound(), row.held.done()), (page - 1, 4));

    let (claims, row) = arrivals_behind_stood_tasks(page, 8);
    assert_eq!(claims, BTreeMap::from([(1, 4)]), "one page, one wait");
    assert_eq!((row.held.at_bound(), row.held.done()), (page, 4));

    let (claims, row) = arrivals_behind_stood_tasks(2 * page, 8);
    assert_eq!(claims, BTreeMap::from([(2, 4)]), "two pages, two waits");
    assert_eq!((row.held.at_bound(), row.held.done()), (2 * page, 4));
}

#[test]
fn a_batch_behind_three_and_four_pages_of_resting_tasks_waits_three_and_five_to_eight_idle_waits() {
    let page = tod::serve::run::PAGE.get();
    let (claims, row) = arrivals_behind_stood_tasks(3 * page, 9);
    assert_eq!(claims, BTreeMap::from([(3, 4)]), "three pages");
    assert_eq!((row.held.at_bound(), row.held.done()), (3 * page, 4));

    let (claims, row) = arrivals_behind_stood_tasks(4 * page, 9);
    let expected = BTreeMap::from([(5, 1), (6, 1), (7, 1), (8, 1)]);
    assert_eq!(claims, expected, "four pages");
    assert_eq!((row.held.at_bound(), row.held.done()), (4 * page, 4));
}

/// One task arrives inside each wait of `lands`, after all `stood` tasks reach the restart bound. Each returned
/// pair holds a landing wait and the wait that the arrival's claim follows.
fn lone_arrivals_behind_stood_tasks(
    stood: usize,
    lands: &[usize],
    waits: usize,
) -> Vec<(usize, usize)> {
    let (case, clock) = stood_tasks("serve-stand-lone", stood);
    let (layout, at) = (case.layout(), lands.to_vec());
    let each: Each = Box::new(move |waited| {
        if let Some(nth) = at.iter().position(|land| *land == waited) {
            support::append(&layout, &[format!("n{nth}").as_str()]);
        }
    });
    let row = measured(&case, &clock, Course::quiet(waits, each));
    let claims = row.claims();
    let pairs: Vec<(usize, usize)> = lands.iter().copied().zip(claims.iter().copied()).collect();
    eprintln!(
        "stand: {stood} tasks at the bound, one arrival inside each of the waits {lands:?}: claimed behind \
         the waits {claims:?}, idle waits to each claim {:?}; at the bound {}, done {}",
        idle_waits(&pairs),
        row.held.at_bound(),
        row.held.done(),
    );
    assert_eq!(claims.len(), lands.len(), "one claim an arrival");
    assert_eq!((row.held.at_bound(), row.held.done()), (stood, lands.len()));
    case.finish();
    pairs
}

fn idle_waits(pairs: &[(usize, usize)]) -> Vec<usize> {
    pairs.iter().map(|(land, claim)| claim - land).collect()
}

const LANDS: [usize; 6] = [1, 14, 27, 40, 53, 66];
const LATER: [usize; 6] = [1, 14, 28, 41, 55, 68];

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn one_arrival_behind_a_page_of_tasks_at_the_bound_waits_one_or_two_idle_waits() {
    let page = tod::serve::run::PAGE.get();
    let pairs = lone_arrivals_behind_stood_tasks(page, &LATER, 74);
    assert_eq!(idle_waits(&pairs), [2, 2, 1, 1, 2, 2]);
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn one_arrival_behind_a_page_and_a_half_of_tasks_at_the_bound_waits_one_idle_wait_or_none() {
    let page = tod::serve::run::PAGE.get();
    let pairs = lone_arrivals_behind_stood_tasks(page + page / 2, &LATER, 74);
    assert_eq!(idle_waits(&pairs), [0, 0, 1, 1, 0, 0]);
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn one_arrival_behind_two_pages_of_tasks_at_the_bound_waits_two_to_five_idle_waits() {
    let page = tod::serve::run::PAGE.get();
    let pairs = lone_arrivals_behind_stood_tasks(2 * page, &LANDS, 78);
    assert_eq!(idle_waits(&pairs), [4, 5, 3, 4, 2, 3]);
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn one_arrival_behind_two_pages_and_two_tasks_at_the_bound_waits_up_to_two_idle_waits() {
    let page = tod::serve::run::PAGE.get();
    let pairs = lone_arrivals_behind_stood_tasks(2 * page + 2, &LANDS, 78);
    assert_eq!(idle_waits(&pairs), [1, 2, 0, 1, 2, 0]);
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn one_arrival_behind_four_pages_of_tasks_at_the_bound_waits_four_to_eleven_idle_waits() {
    let page = tod::serve::run::PAGE.get();
    let lands: Vec<usize> = (0..20).map(|nth| 1 + 21 * nth).collect();
    let pairs = lone_arrivals_behind_stood_tasks(4 * page, &lands, 420);
    let idle = idle_waits(&pairs);
    assert_eq!(
        (idle.iter().min(), idle.iter().max()),
        (Some(&4), Some(&11))
    );
}

/// `arrivals` tasks arrive after all `stood` tasks reach the restart bound. Two workers of distinct ids then
/// step over the root, each to its first idle step in every round, and the worker that steps first alternates.
/// Each vector records the rounds in which its worker claims a task.
fn two_workers_behind_stood_tasks(
    stood: usize,
    arrivals: usize,
    rounds: usize,
) -> ([Vec<usize>; 2], Held) {
    let (case, clock) = stood_tasks("serve-stand-pair", stood);
    let ids: Vec<String> = (0..arrivals).map(|n| format!("n{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    support::append(&case.layout(), &ids);
    let Wired {
        opened,
        fixed,
        clock: host_clock,
        entropy,
        ..
    } = support::wired(&case, &clock);
    let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
    let mut workers = [
        Stepper::new(ports.clone(), fixed.runner.clone()).expect("a worker"),
        Stepper::new(ports, fixed.runner.clone()).expect("a second worker"),
    ];
    let mut seen = [Vec::new(), Vec::new()];
    for round in 0..rounds {
        for turn in 0..2 {
            let at = (round + turn) % 2;
            for spun in 0.. {
                assert!(spun < SPIN, "a worker took {SPIN} steps with no idle step");
                let stepped = workers[at].step();
                let idle = stepped.idle();
                seen[at].push(stepped);
                if idle {
                    break;
                }
            }
        }
        clock.advance(TERM);
    }
    drop(workers);
    let claims = [
        waits_before(&seen[0], PassKind::Claimed),
        waits_before(&seen[1], PassKind::Claimed),
    ];
    let held = Held::read(&case.layout(), &clock);
    eprintln!(
        "stand: two workers, {stood} tasks at the bound, {arrivals} arrivals and {rounds} rounds: the first \
         worker claims in its rounds {:?}, the second in its rounds {:?}; at the bound {}, done {}",
        claims[0],
        claims[1],
        held.at_bound(),
        held.done(),
    );
    case.finish();
    (claims, held)
}

#[test]
fn two_workers_behind_two_pages_of_resting_tasks_claim_a_batch_whole_in_the_third_round() {
    let page = tod::serve::run::PAGE.get();
    let (claims, held) = two_workers_behind_stood_tasks(2 * page, 8, 8);
    assert_eq!(claims, [vec![2; 8], vec![]]);
    assert_eq!((held.at_bound(), held.done()), (2 * page, 8));
}

const FAR: u64 = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Parks {
    Never,
    Pending,
    Handled,
}

struct Parker {
    parks: Parks,
    salt: u128,
}

fn awaited(salt: u128) -> CorrelationId {
    CorrelationId::mint(Timestamp::from_millis(START), salt).expect("a wait's id")
}

impl ScriptedPeer for Parker {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) if self.parks != Parks::Never => {
                let deadline = Timestamp::from_millis(START + FAR * TERM);
                let rule = CancelRule::WithTask;
                let trigger = Trigger::CompletionEvent;
                let wait = WaitRequest::new(awaited(self.salt), trigger, deadline, rule);
                let handled = match self.parks {
                    Parks::Handled => context.pending_events.clone(),
                    Parks::Never | Parks::Pending => Vec::new(),
                };
                let step = Step::new(handled, vec![wait], Vec::new(), StepEnd::Park);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(RunReply::WakeContext(context)) => {
                let handled = context.pending_events.clone();
                let step = Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish);
                PeerMove::Ask(RunRequest::CommitStep(step))
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

const SALT: usize = 1_000;

fn parkers(parks: Parks) -> Peers {
    let salt = AtomicUsize::new(SALT);
    Box::new(move |_| {
        let salt = salt.fetch_add(1, Ordering::SeqCst) as u128;
        Box::new(Parker { parks, salt })
    })
}

fn parked_tasks(name: &str, parked: usize) -> (Case, StoreClock) {
    let ids: Vec<String> = (0..parked).map(|n| format!("p{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (case, clock) = set_up(name, &ids);
    let mut course = Course::quiet(1, Box::new(|_| {}));
    course.peers = Some(parkers(Parks::Pending));
    assert_eq!(coursed(&case, &clock, course).0, 0, "the loop's status");
    let held = Held::read(&case.layout(), &clock);
    let pending = |event: &&Event| event.status == EventStatus::Pending;
    assert_eq!(waiting(&held), parked);
    assert_eq!(held.events.iter().filter(pending).count(), parked);
    (case, clock)
}

fn waiting(held: &Held) -> usize {
    let waiting = |task: &&Task| task.state == TaskState::Waiting;
    held.tasks.iter().filter(waiting).count()
}

fn arrivals_behind_parked_tasks(parked: usize, waits: usize) -> (BTreeMap<usize, usize>, Row) {
    let (case, clock) = parked_tasks("serve-park-behind", parked);
    support::append(&case.layout(), &["n0", "n1", "n2", "n3"]);
    let mut course = Course::quiet(waits, Box::new(|_| {}));
    course.peers = Some(parkers(Parks::Never));
    let row = measured(&case, &clock, course);
    let by_wait = by_wait(&row.claims());
    let count = passes(&row.steps);
    eprintln!(
        "stand: {parked} tasks parked with their event pending, then four arrivals and {waits} rounds: \
         claims by wait {by_wait:?}; started {}, finished {}, idle {}; waiting {}, at the bound {}, done {}",
        count.started,
        count.finished,
        count.idle,
        waiting(&row.held),
        row.held.at_bound(),
        row.held.done(),
    );
    case.finish();
    (by_wait, row)
}

#[test]
fn a_page_of_parked_tasks_with_pending_events_holds_a_batch_one_idle_wait_a_page() {
    let page = tod::serve::run::PAGE.get();
    let (claims, row) = arrivals_behind_parked_tasks(page - 1, 4);
    assert_eq!(claims, BTreeMap::from([(0, 4)]), "below a page");
    assert_eq!((row.held.at_bound(), row.held.done()), (0, 4));

    let (claims, row) = arrivals_behind_parked_tasks(page, 4);
    assert_eq!(claims, BTreeMap::from([(1, 4)]), "one page");
    assert_eq!((row.held.at_bound(), row.held.done()), (0, 4));

    let (claims, row) = arrivals_behind_parked_tasks(4 * page, 8);
    assert_eq!(claims, BTreeMap::from([(4, 4)]), "four pages");
    assert_eq!((row.held.at_bound(), row.held.done()), (0, 4));
}

fn lone_arrivals_behind_parked_tasks(parked: usize, lands: &[usize], waits: usize) -> Vec<usize> {
    let (case, clock) = parked_tasks("serve-park-lone", parked);
    let (layout, at) = (case.layout(), lands.to_vec());
    let mut course = Course::quiet(
        waits,
        Box::new(move |waited| {
            if let Some(nth) = at.iter().position(|land| *land == waited) {
                support::append(&layout, &[format!("n{nth}").as_str()]);
            }
        }),
    );
    course.peers = Some(parkers(Parks::Never));
    let row = measured(&case, &clock, course);
    let claims = row.claims();
    let pairs: Vec<(usize, usize)> = lands.iter().copied().zip(claims.iter().copied()).collect();
    let idle = idle_waits(&pairs);
    eprintln!(
        "stand: {parked} tasks parked with their event pending, one arrival inside each of the waits \
         {lands:?}: claimed behind the waits {claims:?}, idle waits to each claim {idle:?}; waiting {}, \
         done {}",
        waiting(&row.held),
        row.held.done(),
    );
    assert_eq!(claims.len(), lands.len(), "one claim an arrival");
    assert_eq!((waiting(&row.held), row.held.done()), (parked, lands.len()));
    case.finish();
    idle
}

#[test]
fn one_arrival_behind_parked_tasks_with_pending_events_waits_up_to_a_page_count_and_one() {
    let page = tod::serve::run::PAGE.get();
    assert_eq!(
        lone_arrivals_behind_parked_tasks(page, &LATER, 74),
        [1, 1, 1, 1, 1, 1]
    );
    assert_eq!(
        lone_arrivals_behind_parked_tasks(page + page / 2, &LATER, 74),
        [0, 0, 1, 1, 0, 0]
    );
    assert_eq!(
        lone_arrivals_behind_parked_tasks(2 * page, &LANDS, 78),
        [3, 2, 3, 2, 3, 2]
    );
}

fn arrivals_behind_parked_and_stood_tasks(parked: usize, stood: usize) -> BTreeMap<usize, usize> {
    let (case, clock) = parked_tasks("serve-park-stand", parked);
    stand(&case, &clock, stood);
    support::append(&case.layout(), &["n0", "n1", "n2", "n3"]);
    let mut course = Course::quiet(4, Box::new(|_| {}));
    course.peers = Some(parkers(Parks::Never));
    let row = measured(&case, &clock, course);
    let by_wait = by_wait(&row.claims());
    eprintln!(
        "stand: {parked} tasks parked with their event pending and {stood} tasks at the bound, then four \
         arrivals and 4 rounds: claims by wait {by_wait:?}; waiting {}, at the bound {}, done {}",
        waiting(&row.held),
        row.held.at_bound(),
        row.held.done(),
    );
    assert_eq!(
        (waiting(&row.held), row.held.at_bound(), row.held.done()),
        (parked, stood, 4)
    );
    case.finish();
    by_wait
}

#[test]
fn half_a_page_of_parked_tasks_and_half_a_page_at_the_bound_hold_a_batch_one_idle_wait() {
    let half = tod::serve::run::PAGE.get() / 2;
    let claims = arrivals_behind_parked_and_stood_tasks(half, half - 1);
    assert_eq!(
        claims,
        BTreeMap::from([(0, 4)]),
        "one pending event less than a page"
    );
    let claims = arrivals_behind_parked_and_stood_tasks(half, half);
    assert_eq!(claims, BTreeMap::from([(1, 4)]), "a page of pending events");
}

fn park_handled(case: &Case, clock: &StoreClock, parked: usize, waits: usize) {
    let ids: Vec<String> = (0..parked).map(|n| format!("w{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    support::append(&case.layout(), &ids);
    let mut course = Course::quiet(waits, Box::new(|_| {}));
    course.peers = Some(parkers(Parks::Handled));
    assert_eq!(coursed(case, clock, course).0, 0, "the loop's status");
    let held = Held::read(&case.layout(), clock);
    assert_eq!(waiting(&held), parked, "each task parks");
}

/// Each of the `lands.len()` tasks handles its pending events and parks awaiting a completion. When `first` is
/// true, these tasks park before the `stood` tasks stand; otherwise they park afterward.
fn completions_behind_stood_tasks(stood: usize, first: bool, lands: &[usize]) -> Vec<usize> {
    let (case, clock) = set_up("serve-stand-wake", &[]);
    let pages = stood / tod::serve::run::PAGE.get();
    if first {
        park_handled(&case, &clock, lands.len(), 1);
        stand(&case, &clock, stood);
    } else {
        stand(&case, &clock, stood);
        park_handled(&case, &clock, lands.len(), lands.len() * pages + 2);
    }
    let (layout, at) = (case.layout(), lands.to_vec());
    let waits = lands.last().map_or(0, |last| last + 4 * pages + 4);
    let mut course = Course::quiet(waits, completing(layout, at));
    course.peers = Some(parkers(Parks::Never));
    let row = measured(&case, &clock, course);
    let claims = row.claims();
    let pairs: Vec<(usize, usize)> = lands.iter().copied().zip(claims.iter().copied()).collect();
    let idle = idle_waits(&pairs);
    eprintln!(
        "stand: {stood} tasks at the bound, {} tasks parked {} them, one completion inside each of the \
         waits {lands:?}: the woken task claimed behind the waits {claims:?}, idle waits to each claim \
         {idle:?}; waiting {}, at the bound {}, done {}",
        lands.len(),
        if first { "ahead of" } else { "behind" },
        waiting(&row.held),
        row.held.at_bound(),
        row.held.done(),
    );
    assert_eq!(claims.len(), lands.len(), "one claim a completion");
    assert_eq!(
        (waiting(&row.held), row.held.at_bound(), row.held.done()),
        (0, stood, lands.len())
    );
    case.finish();
    idle
}

fn completing(layout: Layout, lands: Vec<usize>) -> Each {
    Box::new(move |waited| {
        if let Some(nth) = lands.iter().position(|land| *land == waited) {
            let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("a spool handle");
            let completion = support::arrival(format!("c{nth}").as_str())
                .with_correlation_id(awaited((SALT + nth) as u128));
            spool
                .append(&support::source(), &completion)
                .expect("the append returns");
        }
    })
}

fn completions_behind_parked_tasks(parked: usize, lands: &[usize]) -> Vec<usize> {
    let (case, clock) = parked_tasks("serve-park-wake", parked);
    let pages = parked / tod::serve::run::PAGE.get();
    let waits = lands.last().map_or(0, |last| last + 4 * pages + 4);
    let mut course = Course::quiet(waits, completing(case.layout(), lands.to_vec()));
    course.peers = Some(parkers(Parks::Never));
    let row = measured(&case, &clock, course);
    let claims = row.claims();
    let pairs: Vec<(usize, usize)> = lands.iter().copied().zip(claims.iter().copied()).collect();
    let idle = idle_waits(&pairs);
    eprintln!(
        "stand: {parked} tasks parked with their event pending, one completion inside each of the waits \
         {lands:?}: the woken task claimed behind the waits {claims:?}, idle waits to each claim {idle:?}; \
         waiting {}, done {}",
        waiting(&row.held),
        row.held.done(),
    );
    assert_eq!(claims.len(), lands.len(), "one claim a completion");
    assert_eq!(
        (waiting(&row.held), row.held.done()),
        (parked - lands.len(), lands.len())
    );
    case.finish();
    idle
}

#[test]
fn a_completion_behind_a_page_of_parked_tasks_with_pending_events_waits_up_to_one_idle_wait() {
    let page = tod::serve::run::PAGE.get();
    assert_eq!(
        completions_behind_parked_tasks(page, &LATER),
        [1, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        completions_behind_parked_tasks(page + 6, &LATER),
        [0, 0, 1, 1, 0, 0]
    );
}

#[test]
fn a_completion_behind_two_pages_of_parked_tasks_waits_up_to_two_idle_waits() {
    let page = tod::serve::run::PAGE.get();
    assert_eq!(
        completions_behind_parked_tasks(2 * page + 6, &LANDS),
        [1, 2, 0, 1, 2, 0]
    );
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn a_completion_behind_a_page_at_the_bound_wakes_its_task_one_or_two_idle_waits_later() {
    let page = tod::serve::run::PAGE.get();
    assert_eq!(
        completions_behind_stood_tasks(page, true, &LATER),
        [1, 2, 2, 1, 1, 2]
    );
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn a_completion_of_a_task_parked_behind_a_page_at_the_bound_waits_one_or_two_idle_waits() {
    let page = tod::serve::run::PAGE.get();
    assert_eq!(
        completions_behind_stood_tasks(page, false, &LATER),
        [2, 2, 1, 1, 2, 2]
    );
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn a_completion_behind_two_pages_at_the_bound_wakes_its_task_two_to_five_idle_waits_later() {
    let page = tod::serve::run::PAGE.get();
    assert_eq!(
        completions_behind_stood_tasks(2 * page, true, &LANDS),
        [5, 4, 3, 2, 4, 3]
    );
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn a_completion_of_a_task_parked_behind_two_pages_at_the_bound_waits_two_to_five_idle_waits() {
    let page = tod::serve::run::PAGE.get();
    assert_eq!(
        completions_behind_stood_tasks(2 * page, false, &LANDS),
        [4, 2, 3, 4, 5, 3]
    );
}

#[derive(Default)]
struct Reads {
    gets: AtomicUsize,
    lists: AtomicUsize,
    rows: AtomicUsize,
    commits: AtomicUsize,
}

impl Reads {
    fn taken(&self) -> [usize; 4] {
        [&self.gets, &self.lists, &self.rows, &self.commits]
            .map(|count| count.swap(0, Ordering::SeqCst))
    }

    fn listed(&self, rows: Result<Vec<Versioned>, PortError>) -> Result<Vec<Versioned>, PortError> {
        self.lists.fetch_add(1, Ordering::SeqCst);
        let found = rows.as_ref().map_or(0, Vec::len);
        self.rows.fetch_add(found, Ordering::SeqCst);
        rows
    }
}

struct Counted {
    inner: Arc<dyn RecordStore>,
    reads: Arc<Reads>,
}

impl RecordStore for Counted {
    fn max_version(&self) -> u64 {
        self.inner.max_version()
    }

    fn now(&self) -> Result<Timestamp, PortError> {
        self.inner.now()
    }

    fn get(&self, key: &Key) -> Result<Option<Versioned>, PortError> {
        self.reads.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.get(key)
    }

    fn scan(&self, kind: RecordKind) -> Result<Vec<Versioned>, PortError> {
        self.reads.listed(self.inner.scan(kind))
    }

    fn event_by_delivery(&self, delivery: &DeliveryId) -> Result<Option<Versioned>, PortError> {
        self.reads.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.event_by_delivery(delivery)
    }

    fn pending_event_summary(&self, source: &SourceId) -> Result<PendingSummary, PortError> {
        self.reads.lists.fetch_add(1, Ordering::SeqCst);
        self.inner.pending_event_summary(source)
    }

    fn pending_events_by_correlation(
        &self,
        correlation: CorrelationId,
        after: Option<EventId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        let rows = self
            .inner
            .pending_events_by_correlation(correlation, after, limit);
        self.reads.listed(rows)
    }

    fn open_waits_of_task(
        &self,
        task: TaskId,
        after: Option<CorrelationId>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.reads
            .listed(self.inner.open_waits_of_task(task, after, limit))
    }

    fn records_with(
        &self,
        entry: &IndexEntry,
        after: Option<&Key>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.reads
            .listed(self.inner.records_with(entry, after, limit))
    }

    fn records_due(
        &self,
        index: DueIndex,
        through: Timestamp,
        after: Option<&(Timestamp, Key)>,
        limit: PageLimit,
    ) -> Result<Vec<Versioned>, PortError> {
        self.reads
            .listed(self.inner.records_due(index, through, after, limit))
    }

    fn commit(&self, transaction: Transaction) -> Result<(), CommitError> {
        self.reads.commits.fetch_add(1, Ordering::SeqCst);
        self.inner.commit(transaction)
    }
}

/// The store clock advances by `tod::serve::run::IDLE` between idle steps. Each entry holds one step's point
/// reads, listing reads, listed rows and commits.
fn idle_pass_reads(case: &Case, clock: &StoreClock, passes: usize) -> Vec<[usize; 4]> {
    let Wired {
        opened,
        fixed,
        clock: host_clock,
        entropy,
        ..
    } = support::wired(case, clock);
    let mut ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
    let reads: Arc<Reads> = Arc::default();
    let inner = Arc::clone(&ports.record_store);
    ports.record_store = Arc::new(Counted {
        inner,
        reads: Arc::clone(&reads),
    });
    let mut stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
    let _ = reads.taken();
    let period = u64::try_from(tod::serve::run::IDLE.as_millis()).expect("a period in 64 bits");
    let mut counted = Vec::new();
    for _ in 0..passes {
        let stepped = stepper.step();
        assert!(stepped.idle(), "{stepped:?}");
        counted.push(reads.taken());
        clock.advance(period);
    }
    counted
}

#[test]
#[ignore = "pins the reads of the seek ahead of ticket 337, which reads on past a page of resting tasks"]
fn an_idle_pass_behind_tasks_at_the_bound_takes_five_point_reads_a_task_of_its_page() {
    let page = tod::serve::run::PAGE.get();
    let (case, clock) = set_up("serve-stand-reads", &[]);
    let empty = idle_pass_reads(&case, &clock, 2);
    stand(&case, &clock, page);
    let one = idle_pass_reads(&case, &clock, 4);
    case.finish();
    let (case, clock) = stood_tasks("serve-stand-reads", 4 * page);
    let four = idle_pass_reads(&case, &clock, 10);
    case.finish();
    let (case, clock) = parked_tasks("serve-park-reads", page);
    let parked = idle_pass_reads(&case, &clock, 4);
    case.finish();
    eprintln!(
        "stand: store calls of one idle pass as [point reads, listing reads, listed rows, commits]: no \
         task {empty:?}; {page} at the bound {one:?}; {} at the bound {four:?}; {page} parked with their \
         event pending {parked:?}",
        4 * page
    );
    let (full, short) = ([322, 4, 128, 1], [130, 4, 64, 1]);
    assert_eq!(empty, [with_walk([2, 4, 0, 1]), [2, 4, 0, 1]]);
    assert_eq!(one, [with_walk(full), short, full, short]);
    assert_eq!(parked, [with_walk(short), short, short, short]);
    let noted = [322, 3, 128, 65];
    let again = [322, 3, 128, 1];
    let walk = [
        with_walk(full),
        noted,
        noted,
        noted,
        short,
        again,
        with_walk(again),
        again,
        full,
    ];
    assert_eq!(four[..9], walk);
    assert_eq!(four[9], [130, 3, 64, 1]);
}

fn with_walk([points, listings, rows, commits]: [usize; 4]) -> [usize; 4] {
    [points + 1, listings + 1, rows, commits]
}

/// Eight marked tasks arrive inside each of the first `RESTART_BOUND` waits, and one unmarked task inside each
/// wait of `lands`. The returned waits are the idle waits from each unmarked task's landing to its start.
fn arrivals_beside_tasks_that_reach_the_bound_in_turn(lands: &[usize]) -> (Vec<usize>, Row) {
    let (case, clock) = set_up("serve-stand-thin", &[]);
    let waves = RESTART_BOUND as usize;
    let waits = lands.last().map_or(0, |last| last + 4);
    let mut course = Course::of(Shape::Submit(Answer::Marked), waits);
    course.calm = 0;
    let (layout, at) = (case.layout(), lands.to_vec());
    course.each = Box::new(move |waited| {
        if waited <= waves {
            let ids: Vec<String> = (0..8).map(|n| format!("t{waited}-{n}")).collect();
            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            support::append(&layout, &ids);
        }
        if at.contains(&waited) {
            support::append(&layout, &[format!("n{waited}").as_str()]);
        }
    });
    let row = measured(&case, &clock, course);
    let starts = waits_before(&row.steps, PassKind::Started);
    let pairs: Vec<(usize, usize)> = lands.iter().copied().zip(starts.iter().copied()).collect();
    let idle = idle_waits(&pairs);
    eprintln!(
        "stand: eight tasks reach the bound a lease term through {waves} terms; one arrival inside each \
         of the waits {lands:?}: started behind the waits {starts:?}, idle waits to each start {idle:?}; at \
         the bound {}, done {}",
        row.held.at_bound(),
        row.held.done(),
    );
    assert_eq!(starts.len(), lands.len(), "one start an unmarked arrival");
    case.finish();
    (idle, row)
}

fn status_behind_one_parked_task(parks: Parks) -> Row {
    let (case, clock) = set_up("serve-park-status", &["p0"]);
    let mut course = Course::quiet(1, Box::new(|_| {}));
    course.peers = Some(parkers(parks));
    assert_eq!(coursed(&case, &clock, course).0, 0, "the loop's status");
    let mut course = Course::quiet(8, Box::new(|_| {}));
    course.peers = Some(parkers(Parks::Never));
    let row = measured(&case, &clock, course);
    assert_eq!(waiting(&row.held), 1, "the task stays parked");
    case.finish();
    row
}

fn source_line(row: &Row) -> &str {
    let source = |line: &&String| line.starts_with("source=");
    row.lines.iter().find(source).expect("the source's line")
}

#[test]
fn one_parked_task_with_its_event_pending_keeps_its_source_busy_under_a_pending_alert() {
    let row = status_behind_one_parked_task(Parks::Pending);
    let line = source_line(&row);
    eprintln!(
        "stand: one task parked with its event pending, eight lease terms on: {line}; pending alerts \
         {}, health {}",
        alerts(&row.lines, "pending"),
        row.health
    );
    assert!(
        line.contains(" state=busy ") && line.contains(" pending=1 "),
        "{line}"
    );
    assert_eq!(alerts(&row.lines, "pending"), 1, "{:?}", row.lines);

    let row = status_behind_one_parked_task(Parks::Handled);
    let line = source_line(&row);
    eprintln!(
        "stand: one task parked with its event handled, eight lease terms on: {line}; pending alerts \
         {}, health {}",
        alerts(&row.lines, "pending"),
        row.health
    );
    assert!(line.contains(" pending=0 "), "{line}");
    assert_eq!(alerts(&row.lines, "pending"), 0, "{:?}", row.lines);
}

#[test]
#[ignore = "pins the seek ahead of ticket 337; its course outlasts the rest of the tasks it brings to the bound"]
fn tasks_that_reach_the_bound_in_turn_hold_later_claims_from_the_sixty_fourth_on() {
    let page = tod::serve::run::PAGE.get();
    let lands = [9, 11, 13, 15, 18, 22, 26, 30];
    let (idle, row) = arrivals_beside_tasks_that_reach_the_bound_in_turn(&lands);
    assert_eq!(idle, [0, 0, 0, 0, 1, 2, 1, 2]);
    assert_eq!((row.held.at_bound(), row.held.done()), (page, lands.len()));
}

#[test]
#[ignore = "runs 50 seconds on the system clock"]
fn in_real_time_two_pages_of_tasks_at_the_bound_hold_each_claim_of_a_batch_ten_seconds() {
    let page = tod::serve::run::PAGE.get();
    let (case, _) = stood_tasks("serve-stand-real", 2 * page);
    support::append(&case.layout(), &["n0", "n1", "n2", "n3"]);
    let started = Instant::now();
    let seen: Arc<Mutex<Vec<u128>>> = Arc::default();
    let log = Arc::clone(&seen);
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(Stepped::Passed(pass)) = stop
            && pass.did == PassKind::Claimed
        {
            log.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(started.elapsed().as_millis());
        }
    });
    let wait: Wait = Box::new(move |period| {
        std::thread::sleep(period);
        if started.elapsed() >= Duration::from_secs(45) {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    let host = Host {
        store_clock: Arc::new(|| Timestamp::from_millis(wall())),
        wait,
        wake: Arc::new(|| {}),
        stops,
        fns: support::fns(),
        read_deadline: tod::serve::READ_DEADLINE,
        read_wait: support::guarded_read(),
    };
    assert_eq!(unwired_entry(support::line(), case.root(), host), 0);
    let seen = seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let held = Held::read(&case.layout(), &StoreClock::at(wall()));
    eprintln!(
        "stand: real time: {} tasks at the bound and four arrivals: claims {seen:?} ms behind the start; \
         at the bound {}, done {}",
        2 * page,
        held.at_bound(),
        held.done(),
    );
    assert_eq!((held.at_bound(), held.done()), (2 * page, 4));
    assert_eq!(seen.len(), 4, "{seen:?}");
    for (nth, at) in seen.iter().enumerate() {
        let due = 10_000 * (nth as u128 + 1);
        assert!((due..due + 3_000).contains(at), "claim {nth} at {at} ms");
    }
    case.finish();
}
