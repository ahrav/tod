#![cfg(target_os = "linux")]

#[path = "service/support.rs"]
mod support;

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use tod::cli::Command;
use tod::operator::{self, Exit};
use tod::serve::Host;
use tod::serve::health::Status;
use tod::serve::layout::Layout;
use tod::serve::run::{self, Faults, Stepped, Stepper, Wait, Woke};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Wired};
use tod_blob_fs::FsBlobStore;
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::ports::runner::{RunPoll, Runner, Submitted};
use tod_core::records::{
    CompartmentId, ContentHash, CorrelationId, Event, EventStatus, PayloadRef, Task, TaskId,
    TaskState, Timestamp,
};
use tod_core::run::RunReply;
use tod_core::trace::TraceLabel;
use tod_core::verbs::{LEASE_TERM_MS, RESTART_BOUND};
use tod_kernel::{EndCause, PassKind};

use support::{Case, START, StoreClock};

const TERM: u64 = LEASE_TERM_MS + 1;

const CALM: usize = 4;

type Switch = Arc<dyn Fn() + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    BlobLock,
    Submit(Answer),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Unavailable,
    Refused,
    Duplicate,
}

struct Gate {
    inner: Arc<dyn Runner>,
    down: Arc<AtomicBool>,
    answer: Answer,
}

impl Runner for Gate {
    fn submit(&self, correlation: CorrelationId, task: TaskId) -> Result<Submitted, PortError> {
        if !self.down.load(Ordering::SeqCst) {
            return self.inner.submit(correlation, task);
        }
        match self.answer {
            Answer::Unavailable => Err(PortError::new(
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

const SPIN: usize = 512;

fn hooks(
    clock: &StoreClock,
    rounds: usize,
    begin: Switch,
    end: Switch,
) -> (Wait, tod::serve::Stops, Steps) {
    let steps: Steps = Arc::default();
    let (seen, begun) = (Arc::clone(&steps), AtomicBool::new(false));
    let since = Arc::new(AtomicUsize::new(0));
    let spun = Arc::clone(&since);
    let stops = support::stops(move |stop| {
        let Stop::Stepped(stepped) = stop else {
            return;
        };
        assert!(
            spun.fetch_add(1, Ordering::SeqCst) < SPIN,
            "the loop took {SPIN} steps with no wait"
        );
        let claimed = matches!(stepped, Stepped::Passed(pass) if pass.did == PassKind::Claimed);
        if claimed && rounds > 0 && !begun.swap(true, Ordering::SeqCst) {
            begin();
        }
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(stepped.clone());
    });
    let (clock, mut waits) = (clock.clone(), 0);
    let wait: Wait = Box::new(move |_| {
        since.store(0, Ordering::SeqCst);
        waits += 1;
        if waits == rounds {
            end();
        }
        clock.advance(TERM);
        if waits >= rounds + CALM {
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
    let Wired {
        layout,
        mut health,
        mut opened,
        fixed,
        clock: host_clock,
        entropy,
    } = support::wired(case, clock);
    health.write(Status::Healthy).expect("the healthy line");
    let mut runner: Arc<dyn Runner> = fixed.runner.clone();
    let (begin, end) = match shape {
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
        Shape::Submit(answer) => {
            let down = Arc::new(AtomicBool::new(false));
            let (inner, up) = (runner, Arc::clone(&down));
            runner = Arc::new(Gate {
                inner,
                down: Arc::clone(&down),
                answer,
            });
            let begin: Switch = Arc::new(move || down.store(true, Ordering::SeqCst));
            let end: Switch = Arc::new(move || up.store(false, Ordering::SeqCst));
            (begin, end)
        }
    };
    let ports = wire::service_ports(&opened, &fixed, host_clock, entropy);
    let faults = Faults::of(&opened);
    let stepper = Stepper::new(ports, runner).expect("a worker");
    let (mut wait, stops, steps) = hooks(clock, rounds, begin, end);
    let mut waited = 0;
    let wait: Wait = Box::new(move |period| {
        waited += 1;
        if let Some((_, id)) = late.filter(|(at, _)| *at == waited) {
            support::append(&layout, &[id]);
        }
        wait(period)
    });
    let status = run::run(stepper, &faults, wait, &stops, &mut health);
    assert_eq!(status, 0, "the loop's status");
    taken(&steps)
}

fn entered(case: &Case, clock: &StoreClock, rounds: usize) -> Vec<Stepped> {
    let layout = case.layout();
    let (begin, end) = lock(&blob_file(&layout, compartment(&layout, clock)));
    let (wait, stops, steps) = hooks(clock, rounds, begin, end);
    let host = Host {
        store_clock: clock.host(),
        wait,
        stops,
    };
    let status = tod::serve::entry(support::line(), case.root(), host);
    assert_eq!(status, 0, "the entry's status");
    taken(&steps)
}

fn set_up(name: &str, arrivals: &[&str]) -> (Case, StoreClock) {
    let (case, clock) = (Case::new(name), StoreClock::at(START));
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(tod::serve::entry(support::line(), case.root(), host), 0);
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
    other: usize,
}

fn passes(steps: &[Stepped]) -> Passes {
    let mut count = Passes::default();
    for step in steps {
        let Stepped::Passed(pass) = step else {
            count.other += 1;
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
    let ports = support::operator_ports(&case.layout(), clock);
    let root = case.root().to_path_buf();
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
            stops,
        };
        tod::serve::entry(support::line(), case.root(), host)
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
    let (wait, stops, steps) = hooks(clock, 0, idle_switch(), idle_switch());
    let host = Host {
        store_clock: clock.host(),
        wait,
        stops,
    };
    assert_eq!(tod::serve::entry(support::line(), case.root(), host), 0);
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
        assert_eq!(support::status(&case.layout()).0, "healthy");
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
            assert_eq!(support::status(&case.layout()).0, "healthy");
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
        stops,
    };
    assert_eq!(tod::serve::entry(support::line(), case.root(), host), 0);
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
    assert_eq!(support::status(&case.layout()).0, "healthy");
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
    let faults = Faults::of(&opened);
    let stepper = Stepper::new(ports, fixed.runner.clone()).expect("a worker");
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
    let status = run::run(stepper, &faults, wait, &stops, &mut health);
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
        assert_eq!(support::status(&case.layout()).0, "healthy");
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
