//! The cases exercise a file-sink write whose operation remains unconfirmed after the append.

#![cfg(target_os = "linux")]

#[path = "../../tod-intake-spool/tests/support/kill.rs"]
mod kill;
#[path = "service/support.rs"]
mod support;

use std::collections::BTreeSet;
use std::io::Write;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use tod::cli::Command;
use tod::operator::{self, Exit};
use tod::serve::health::{HealthFile, Status};
use tod::serve::layout::{Layout, SINK};
use tod::serve::run::{self, Faults, Stepped, Stepper, Wait, Woke};
use tod::serve::setup::{self, Opened};
use tod::serve::stop::Stop;
use tod::serve::wire::{self, Fixed};
use tod_core::port_error::{PortError, PortErrorKind};
use tod_core::ports::clock::Clock;
use tod_core::ports::destination::Destination;
use tod_core::ports::entropy::Entropy;
use tod_core::ports::record_store::{Expect, Record, RecordKind, RecordStore, Transaction};
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::records::{
    Authority, CancelRule, CompartmentId, CorrelationId, DestinationId, EffectKind, Event, EventId,
    EventStatus, Key, Operation, OperationId, OperationState, Receipt, ScopeId, Serves, Task,
    TaskId, TaskState, Timestamp, Trigger, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{EffectRequest, LEASE_TERM_MS, RESTART_BOUND, Step, StepEnd, WaitRequest};
use tod_destination_file::FileDestination;
use tod_host_os::{OsClock, OsEntropy};
use tod_kernel::{EndCause, Kernel, PassKind};

use support::{Case, START, StoreClock};

fn unwired_entry(
    words: Vec<std::ffi::OsString>,
    root: &std::path::Path,
    host: tod::serve::Host,
) -> u8 {
    let stand_in = support::StandIn::serving(&support::keys());
    tod::serve::entry(words, root, host, support::unwired(), stand_in.program())
}

const TERM: u64 = LEASE_TERM_MS + 1;
const DESTINATION: &str = "sink";
const PAYLOAD: &[u8] = b"a held write";
const TEST: &str = "child";
const TOKEN: &str = "@tod-kill ";
const APPENDED: &str = "at appended";
const AT_DELIVER: &str = "at deliver";
const DELIVERED: &str = "delivered";

type Switch = Arc<dyn Fn() + Send + Sync>;

fn idle() -> Switch {
    Arc::new(|| {})
}

/// The payload's length in bytes for a child process of a case; 0 selects `PAYLOAD`.
static PAYLOAD_LEN: AtomicUsize = AtomicUsize::new(0);

fn payload() -> Vec<u8> {
    match PAYLOAD_LEN.load(Ordering::SeqCst) {
        0 => PAYLOAD.to_vec(),
        len => vec![b'x'; len],
    }
}

fn destination() -> DestinationId {
    DestinationId::new(DESTINATION).expect("a destination's name")
}

fn effect() -> EffectRequest {
    let kind = EffectKind::new("comment").expect("an effect's kind");
    EffectRequest::new(kind, destination(), payload())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Bend {
    Straight,
    Dropped,
    Switched,
    Killed,
    Partial,
    Announced,
}

struct Bent {
    sink: Arc<FileDestination>,
    file: PathBuf,
    bend: Bend,
    armed: AtomicBool,
    then: Switch,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn key_prefix(operation: OperationId) -> String {
    format!(r#"{{"key":"{}","#, hex(operation.as_bytes()))
}

fn unknown(detail: &str) -> PortError {
    PortError::new(PortErrorKind::OutcomeUnknown, detail)
}

impl Destination for Bent {
    fn deliver(&self, operation: &Operation, payload: &[u8]) -> Result<Receipt, PortError> {
        if self.bend == Bend::Straight {
            (self.then)();
            let answer = self.sink.deliver(operation, payload);
            (self.then)();
            return answer;
        }
        if !self.armed.swap(false, Ordering::SeqCst) {
            return self.sink.deliver(operation, payload);
        }
        if self.bend == Bend::Announced {
            kill::report(AT_DELIVER);
            let answer = self.sink.deliver(operation, payload);
            kill::report(&format!("{DELIVERED} {}", answer.is_ok()));
            kill::block()
        }
        if self.bend == Bend::Partial {
            let opening = format!("{}\"destination\":\"", key_prefix(operation.id));
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&self.file)
                .expect("the sink's file opens");
            file.write_all(opening.as_bytes())
                .and_then(|()| file.sync_data())
                .expect("the opening half is appended");
            return Err(unknown("the case's append stopped inside its line"));
        }
        let receipt = self.sink.deliver(operation, payload)?;
        match self.bend {
            Bend::Dropped => Err(unknown("the case drops the sink's answer")),
            Bend::Switched => {
                (self.then)();
                Ok(receipt)
            }
            Bend::Killed => {
                kill::report(APPENDED);
                kill::block()
            }
            Bend::Straight | Bend::Partial | Bend::Announced => Ok(receipt),
        }
    }

    fn lookup(&self, operation: &Operation) -> Result<Option<Receipt>, PortError> {
        self.sink.lookup(operation)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Exit,
    Stepped,
    Again,
    Finish,
    Park,
    ParkOrFinish,
    StepOrFinish,
    AskOnce,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Said {
    Listed(Vec<OperationState>),
    Effect(OperationState),
    Refused(String),
    Stepped,
    Record,
}

type Log = Arc<Mutex<Vec<Said>>>;

const PARK_TERMS: u64 = 20;

struct Peer {
    log: Log,
    then: Then,
    answered: Switch,
    handled: Vec<EventId>,
    replied: bool,
    stepping: bool,
    parks: u64,
    sent: bool,
    reads: Option<Key>,
    reading: bool,
}

impl Peer {
    fn say(&self, said: Said) {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(said);
    }

    fn step(&self, waits: Vec<WaitRequest>, then: StepEnd) -> PeerMove {
        let step = Step::new(self.handled.clone(), waits, Vec::new(), then);
        PeerMove::Ask(RunRequest::CommitStep(step))
    }

    /// `ParkOrFinish` and `StepOrFinish` select `Finish` when `RunReply::Effect` reports
    /// `OperationState::Confirmed`.
    fn chosen(&self) -> Then {
        let finishes = matches!(self.then, Then::ParkOrFinish | Then::StepOrFinish);
        if finishes && self.sent {
            Then::Finish
        } else {
            self.then
        }
    }

    fn after(&mut self) -> PeerMove {
        if std::mem::replace(&mut self.replied, true) {
            return PeerMove::Exit;
        }
        (self.answered)();
        match self.chosen() {
            Then::Exit | Then::Stepped | Then::StepOrFinish => PeerMove::Exit,
            Then::Again => PeerMove::Ask(RunRequest::RequestEffect(effect())),
            Then::Finish | Then::AskOnce => self.step(Vec::new(), StepEnd::Finish),
            Then::Park | Then::ParkOrFinish => {
                let at = Timestamp::from_millis(START);
                let salt = 7 + self.parks;
                let id = CorrelationId::mint(at, u128::from(salt)).expect("a wait's id");
                let terms = (self.parks + 1) * PARK_TERMS;
                let deadline = Timestamp::from_millis(START + terms * TERM);
                let rule = CancelRule::WithTask;
                let wait = WaitRequest::new(id, Trigger::CompletionEvent, deadline, rule);
                self.step(vec![wait], StepEnd::Park)
            }
        }
    }
}

impl ScriptedPeer for Peer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        match reply {
            None => match self.reads.take() {
                Some(key) => {
                    self.reading = true;
                    PeerMove::Ask(RunRequest::Read(key))
                }
                None => PeerMove::Ask(RunRequest::WakeContext),
            },
            Some(RunReply::Record(_)) => {
                self.reading = false;
                self.say(Said::Record);
                PeerMove::Ask(RunRequest::WakeContext)
            }
            Some(RunReply::WakeContext(context)) => {
                self.handled.clone_from(&context.pending_events);
                let states: Vec<OperationState> =
                    context.operations.iter().map(|row| row.state).collect();
                self.say(Said::Listed(states.clone()));
                let confirmed = |state: &OperationState| *state == OperationState::Confirmed;
                let asked = self.then == Then::AskOnce && !states.is_empty();
                if asked || (!states.is_empty() && states.iter().all(confirmed)) {
                    self.replied = true;
                    self.step(Vec::new(), StepEnd::Finish)
                } else if matches!(self.then, Then::Stepped | Then::StepOrFinish)
                    && !self.handled.is_empty()
                {
                    self.stepping = true;
                    let (handled, effects) = (self.handled.clone(), vec![effect()]);
                    let step = Step::new(handled, Vec::new(), effects, StepEnd::Continue);
                    PeerMove::Ask(RunRequest::CommitStep(step))
                } else {
                    PeerMove::Ask(RunRequest::RequestEffect(effect()))
                }
            }
            Some(RunReply::Effect(_, state)) => {
                self.say(Said::Effect(*state));
                self.sent = *state == OperationState::Confirmed;
                self.after()
            }
            Some(RunReply::Refused(refusal)) => {
                if std::mem::take(&mut self.reading) {
                    self.say(Said::Refused(format!("Read: {refusal:?}")));
                    return PeerMove::Ask(RunRequest::WakeContext);
                }
                self.say(Said::Refused(format!("{refusal:?}")));
                self.after()
            }
            Some(RunReply::Stepped) => {
                self.say(Said::Stepped);
                if std::mem::take(&mut self.stepping) {
                    (self.answered)();
                    PeerMove::Ask(RunRequest::RequestEffect(effect()))
                } else {
                    PeerMove::Exit
                }
            }
            Some(_) => PeerMove::Exit,
        }
    }
}

fn opened(layout: &Layout, clock: &StoreClock, publish: bool) -> Opened {
    let set: BTreeSet<DestinationId> = publish.then(destination).into_iter().collect();
    let entropy = OsEntropy::system().expect("the host's entropy");
    let ids: (&dyn Clock, &dyn Entropy) = (&OsClock::system(), &entropy);
    let made = setup::set_up(
        layout,
        &clock.host(),
        &set,
        ids,
        &support::no_stops(),
        support::fns(),
    );
    made.unwrap_or_else(|reason| panic!("the root sets up: {reason:?}"))
}

fn publishing(name: &str, arrivals: &[&str]) -> (Case, StoreClock) {
    let (case, clock) = (Case::new(name), StoreClock::at(START));
    drop(opened(&case.layout(), &clock, true));
    support::append(&case.layout(), arrivals);
    (case, clock)
}

#[derive(Clone)]
struct Plan {
    bend: Bend,
    then: Then,
    switched: Switch,
    answered: Switch,
}

impl Plan {
    fn of(bend: Bend, then: Then) -> Self {
        Self {
            bend,
            then,
            switched: idle(),
            answered: idle(),
        }
    }

    fn straight() -> Self {
        Self::of(Bend::Straight, Then::Exit)
    }
}

const SPIN: usize = 512;

/// The loop's wait advances the store clock and then calls the hook with the number of waits so far.
type Hook = Arc<dyn Fn(usize) + Send + Sync>;

fn taken<T: Clone>(held: &Arc<Mutex<Vec<T>>>) -> Vec<T> {
    held.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn looped_over(
    layout: &Layout,
    clock: &StoreClock,
    opened: Opened,
    plan: &Plan,
    rounds: usize,
) -> (Vec<Stepped>, Vec<Said>) {
    let hook: Hook = Arc::new(|_| ());
    looped_hooked(layout, clock, opened, plan, rounds, hook, None)
}

fn looped_hooked(
    layout: &Layout,
    clock: &StoreClock,
    opened: Opened,
    plan: &Plan,
    rounds: usize,
    hook: Hook,
    reads: Option<Key>,
) -> (Vec<Stepped>, Vec<Said>) {
    let (status, steps, said) =
        looped_from(layout, clock, opened, plan, rounds, hook, reads, &|| ());
    assert_eq!(status, 0, "the loop's status");
    (steps, said)
}

/// `looped_from` calls `ready` once before the first step.
#[expect(clippy::too_many_arguments, reason = "the loop's parts, one a name")]
fn looped_from(
    layout: &Layout,
    clock: &StoreClock,
    opened: Opened,
    plan: &Plan,
    rounds: usize,
    hook: Hook,
    reads: Option<Key>,
    ready: &dyn Fn(),
) -> (u8, Vec<Stepped>, Vec<Said>) {
    let fixed = Fixed::default();
    let host_clock = Arc::new(OsClock::system());
    let entropy = Arc::new(OsEntropy::system().expect("the host's entropy"));
    let mut ports = wire::service_ports(&opened, &fixed, host_clock.clone(), entropy);
    ports.destination = Arc::new(Bent {
        sink: opened.sink.clone(),
        file: layout.data().join(SINK),
        bend: plan.bend,
        armed: AtomicBool::new(true),
        then: plan.switched.clone(),
    });
    let log: Log = Arc::default();
    let runner = Arc::new(InMemoryRunner::default());
    let (said, then, answered) = (Arc::clone(&log), plan.then, plan.answered.clone());
    let runs = AtomicUsize::new(0);
    runner.on_submit(Box::new(move |_| {
        Box::new(Peer {
            log: Arc::clone(&said),
            then,
            answered: answered.clone(),
            handled: Vec::new(),
            replied: false,
            stepping: false,
            parks: runs.fetch_add(1, Ordering::SeqCst) as u64,
            sent: false,
            reads: reads.clone(),
            reading: false,
        })
    }));
    let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
    let region = args.region().clone();
    let mut health = HealthFile::new(layout, region, host_clock, support::no_stops());
    health.write(Status::Starting).expect("the starting line");
    health.write(Status::Healthy).expect("the healthy line");
    let faults = Faults::of(&opened, &opened.spool);
    let stepper = Stepper::new(ports, runner).expect("a worker");
    let board = support::board(&stepper, &health, &opened.spool);
    let steps: Arc<Mutex<Vec<Stepped>>> = Arc::default();
    let (seen, spun) = (Arc::clone(&steps), Arc::new(AtomicUsize::new(0)));
    let since = Arc::clone(&spun);
    let stops = support::stops(move |stop| {
        if let Stop::Stepped(stepped) = stop {
            let count = spun.fetch_add(1, Ordering::SeqCst);
            assert!(count < SPIN, "the loop took {SPIN} steps with no wait");
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(stepped.clone());
        }
    });
    let (clock, mut waits) = (clock.clone(), 0);
    let wait: Wait = Box::new(move |_| {
        since.store(0, Ordering::SeqCst);
        waits += 1;
        clock.advance(TERM);
        hook(waits);
        if waits >= rounds {
            Woke::Done
        } else {
            Woke::Again
        }
    });
    ready();
    let status = run::run(stepper, &faults, wait, &stops, &mut health, &board);
    (status, taken(&steps), taken(&log))
}

fn looped(
    case: &Case,
    clock: &StoreClock,
    plan: &Plan,
    rounds: usize,
) -> (Vec<Stepped>, Vec<Said>) {
    let layout = case.layout();
    let opened = opened(&layout, clock, true);
    looped_over(&layout, clock, opened, plan, rounds)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Passes {
    claimed: usize,
    started: usize,
    not_started: usize,
    relayed: usize,
    finished: usize,
    parked: usize,
    cancelled: usize,
    gone: usize,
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
            PassKind::Started => count.started += 1,
            PassKind::Relayed(_) => count.relayed += 1,
            PassKind::Idle => count.idle += 1,
            PassKind::Ended(EndCause::NotStarted) => count.not_started += 1,
            PassKind::Ended(EndCause::Finished) => count.finished += 1,
            PassKind::Ended(EndCause::Parked) => count.parked += 1,
            PassKind::Ended(EndCause::Cancelled) => count.cancelled += 1,
            PassKind::Ended(EndCause::PeerGone) => count.gone += 1,
            PassKind::Quiet | PassKind::Ended(_) => count.other += 1,
        }
    }
    count
}

struct Held {
    operations: Vec<Operation>,
    tasks: Vec<Task>,
    events: Vec<Event>,
    sink: Vec<u8>,
}

impl Held {
    fn read(case: &Case, clock: &StoreClock) -> Self {
        Self::read_at(&case.layout(), clock)
    }

    fn read_at(layout: &Layout, clock: &StoreClock) -> Self {
        let records = support::open_records(layout, clock);
        let rows = support::rows(&records, RecordKind::Operation).into_iter();
        let operations = rows.map(|row| match row {
            Record::Operation(operation) => operation,
            other => panic!("{other:?} under an operation key"),
        });
        Self {
            operations: operations.collect(),
            tasks: support::tasks(&records),
            events: support::events(&records),
            sink: std::fs::read(layout.data().join(SINK)).expect("the sink reads"),
        }
    }

    fn lines(&self) -> usize {
        self.sink.iter().filter(|&&byte| byte == b'\n').count()
    }

    fn holds(&self, operation: OperationId) -> bool {
        let key = key_prefix(operation);
        let end = self.sink.iter().rposition(|&byte| byte == b'\n');
        let complete = &self.sink[..end.map_or(0, |at| at + 1)];
        let mut lines = complete.split(|&byte| byte == b'\n');
        lines.any(|line| line.starts_with(key.as_bytes()))
    }

    fn stands(&self, operation: OperationId) -> (OperationState, Option<String>, bool) {
        let row = self.operations.iter().find(|row| row.id == operation);
        let row = row.expect("the operation's row");
        let receipt = row
            .receipt
            .as_ref()
            .map(|receipt| receipt.as_str().to_owned());
        (row.state, receipt, self.holds(operation))
    }

    fn task(&self, id: TaskId) -> &Task {
        let found = self.tasks.iter().find(|task| task.id == id);
        found.expect("the task's row")
    }

    fn handled(&self) -> usize {
        let handled = |event: &&Event| event.status == EventStatus::Handled;
        self.events.iter().filter(handled).count()
    }
}

fn status(case: &Case, clock: &StoreClock) -> Vec<String> {
    status_at(&case.layout(), case.root(), clock)
}

fn status_at(layout: &Layout, root: &std::path::Path, clock: &StoreClock) -> Vec<String> {
    let ports = support::operator_ports(layout, clock);
    let root = root.to_path_buf();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = operator::run(&Command::Status { root }, &ports, &mut out, &mut err);
    assert_eq!(exit, Exit::Ran, "{}", String::from_utf8_lossy(&err));
    let text = String::from_utf8(out).expect("the status prints UTF-8");
    text.lines().map(str::to_owned).collect()
}

fn cancel(root: &std::path::Path, clock: &StoreClock) -> String {
    let layout = Layout::new(root).expect("the case root resolves");
    let tasks = support::tasks(&support::open_records(&layout, clock));
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    let command = Command::Cancel {
        root: root.to_path_buf(),
        task: tasks[0].id,
    };
    let ports = support::operator_ports(&layout, clock);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = operator::run(&command, &ports, &mut out, &mut err);
    assert_eq!(exit, Exit::Ran, "{}", String::from_utf8_lossy(&err));
    String::from_utf8(out).expect("the cancel prints UTF-8")
}

fn cancels(case: &Case, clock: &StoreClock) -> Switch {
    let (root, clock) = (case.root().to_path_buf(), clock.clone());
    Arc::new(move || {
        let line = cancel(&root, &clock);
        assert!(line.trim_end().ends_with("state=cancelled"), "{line}");
    })
}

fn reconciled_by_hand(case: &Case, clock: &StoreClock, operation: OperationId) -> OperationState {
    let layout = case.layout();
    let mut ports = support::operator_ports(&layout, clock);
    let sink = FileDestination::open(&layout.data().join(SINK)).expect("the sink opens");
    ports.destination = Arc::new(sink);
    let worker = WorkerId::mint(Timestamp::from_millis(0), 2).expect("a worker's id");
    let answer = Kernel::new(ports, worker).reconcile(operation);
    answer.expect("the reconcile answers")
}

fn lock(layout: &Layout) -> (Switch, Switch) {
    let file = layout
        .data()
        .join(tod::stores::RECORDS)
        .join(tod_store_sqlite::FILE_NAME);
    let peer = Connection::open(file).expect("a second connection on the record file");
    let peer = Arc::new(Mutex::new(peer));
    let held = Arc::clone(&peer);
    let begin: Switch = Arc::new(move || {
        let peer = held.lock().unwrap_or_else(PoisonError::into_inner);
        peer.execute_batch("BEGIN IMMEDIATE")
            .expect("the second connection takes the write lock");
    });
    let end: Switch = Arc::new(move || {
        let peer = peer.lock().unwrap_or_else(PoisonError::into_inner);
        if !peer.is_autocommit() {
            peer.execute_batch("ROLLBACK")
                .expect("the second connection gives the write lock back");
        }
    });
    (begin, end)
}

const AWAY: usize = 64;
const AFRESH: usize = 16;
const LINE: &str = "line-1";

fn one(held: &Held) -> OperationId {
    assert_eq!(held.operations.len(), 1, "{:?}", held.operations);
    held.operations[0].id
}

fn confirmed_at_a_wake(road: &str, case: &Case, clock: &StoreClock, operation: OperationId) {
    let (steps, said) = looped(case, clock, &Plan::straight(), 3);
    let (count, held) = (passes(&steps), Held::read(case, clock));
    let confirmed = (OperationState::Confirmed, Some(LINE.to_owned()), true);
    assert_eq!(held.stands(operation), confirmed, "{road}");
    let listed = Said::Listed(vec![OperationState::Confirmed]);
    assert_eq!(said, [listed, Said::Stepped], "{road}");
    let ended = (held.tasks[0].state, held.handled(), held.lines());
    assert_eq!(ended, (TaskState::Done, 1, 1), "{road}");
    eprintln!(
        "held: {road}: with no cancel the next wake confirms: claimed {}, finished {}; the operation \
         Confirmed with {LINE}, the task done, {} line in the sink",
        count.claimed,
        count.finished,
        held.lines()
    );
}

fn unconfirmed_for_good(
    road: &str,
    case: &Case,
    clock: &StoreClock,
    left: OperationState,
    claims: usize,
) {
    let held = Held::read(case, clock);
    let operation = one(&held);
    let open = (left, None, true);
    assert_eq!(held.stands(operation), open, "{road}: {AWAY} lease terms");
    assert_eq!(held.tasks[0].state, TaskState::Cancelled, "{road}");
    assert_eq!(claims, 0, "{road}: claims behind the cancel");
    let (steps, said) = looped(case, clock, &Plan::straight(), AFRESH);
    let fresh = passes(&steps);
    let woke = (fresh.claimed, fresh.started, said.len());
    assert_eq!(woke, (0, 0, 0), "{road}: a fresh start");
    let held = Held::read(case, clock);
    assert_eq!(held.stands(operation), open, "{road}: a fresh start");
    let lines = status(case, clock);
    let key = hex(operation.as_bytes());
    let names = |line: &&String| line.contains(&key) || line.contains("operation");
    let named = lines.iter().filter(names).count();
    eprintln!(
        "held: {road}: behind a cancel, {} lease terms ({} ms) and a fresh start the operation stands \
         {left:?}, receipt stored: false, line held: true; claims behind the cancel: {claims} and {}; \
         idle passes of the fresh start: {}; status prints {} lines, {named} of the operation: {lines:?}",
        AWAY + AFRESH,
        (AWAY + AFRESH) as u64 * TERM,
        fresh.claimed,
        fresh.idle,
        lines.len()
    );
    assert_eq!(named, 0, "{lines:?}");
    support::pause(&case.layout(), clock);
    support::resume(&case.layout(), clock);
    let again = cancel(case.root(), clock);
    assert!(again.trim_end().ends_with("state=cancelled"), "{again}");
    let held = Held::read(case, clock);
    assert_eq!(held.stands(operation), open, "{road}: the operator's words");
    let by_hand = reconciled_by_hand(case, clock, operation);
    assert_eq!(by_hand, OperationState::Confirmed, "{road}");
    let held = Held::read(case, clock);
    let confirmed = (OperationState::Confirmed, Some(LINE.to_owned()), true);
    assert_eq!(held.stands(operation), confirmed, "{road}: by hand");
}

#[test]
fn the_service_as_wired_sends_nothing_for_an_asked_effect() {
    let (case, clock) = (Case::new("serve-held-wired"), StoreClock::at(START));
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(unwired_entry(support::line(), case.root(), host), 0);
    support::append(&case.layout(), &["a"]);
    let wired = support::wired(&case, &clock);
    let plan = Plan::of(Bend::Straight, Then::Finish);
    let rounds = RESTART_BOUND as usize + 4;
    let (steps, said) = looped_over(&case.layout(), &clock, wired.opened, &plan, rounds);
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    let operation = one(&held);
    let intended = (OperationState::Intended, None, false);
    assert_eq!(held.stands(operation), intended, "{said:?}");
    assert!(
        held.sink.is_empty(),
        "the sink holds {} bytes",
        held.sink.len()
    );
    let refused = |word: &str| Said::Refused(word.to_owned());
    let first = [Said::Listed(vec![]), refused("Denied"), refused("Invalid")];
    assert_eq!(said[..3], first, "{said:?}");
    let task = &held.tasks[0];
    let lines = status(&case, &clock);
    eprintln!(
        "held: as wired: the first run is answered {:?}; operation rows 1, {:?}; the sink holds {} bytes; \
         behind {rounds} lease terms the task stands {:?} with {} grants and no step; claimed {}, \
         started {}, ended with no step {}; refusals answered {}; status alerts: restarts {}",
        &said[..3],
        held.operations[0].state,
        held.sink.len(),
        task.state,
        task.grants_since_step,
        count.claimed,
        count.started,
        count.gone,
        said.iter()
            .filter(|said| matches!(said, Said::Refused(_)))
            .count(),
        alerts(&lines, "restarts")
    );
    let stood = (task.state, task.grants_since_step);
    assert_eq!(stood, (TaskState::Running, RESTART_BOUND), "{said:?}");
    assert_eq!(alerts(&lines, "restarts"), 1, "{lines:?}");
    case.finish();
}

#[test]
fn a_cancel_between_the_intent_and_the_send_leaves_the_operation_intended() {
    let (case, clock) = publishing("serve-held-intended", &["a"]);
    let plan = Plan {
        bend: Bend::Straight,
        then: Then::Stepped,
        switched: idle(),
        answered: cancels(&case, &clock),
    };
    let (steps, said) = looped(&case, &clock, &plan, 4);
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    let operation = one(&held);
    let intended = (OperationState::Intended, None, false);
    assert_eq!(held.stands(operation), intended, "{said:?}");
    assert_eq!(said, [Said::Listed(vec![]), Said::Stepped]);
    let ended = (held.tasks[0].state, held.handled(), held.sink.len());
    assert_eq!(ended, (TaskState::Cancelled, 1, 0), "{said:?}");
    eprintln!(
        "held: intended: a cancel between the step that stores the intent and the run's send leaves \
         the operation Intended, the sink at 0 bytes, the event handled; claimed {}, started {}",
        count.claimed, count.started
    );
    case.finish();
}

#[test]
fn the_service_refuses_a_root_whose_scope_may_publish() {
    let (case, clock) = publishing("serve-held-refused", &[]);
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(unwired_entry(support::line(), case.root(), host), 1);
    let (status, reason) = support::status(&case.layout());
    assert_eq!(
        (status.as_str(), reason.as_str()),
        ("unhealthy", Some("stores"))
    );
    case.finish();
}

fn left_open(road: &str, bend: Bend, left: OperationState, reply: Said) {
    let (case, clock) = publishing(&format!("serve-held-{road}-control"), &["a"]);
    let (begin, end) = lock(&case.layout());
    let plan = Plan {
        bend,
        then: Then::Finish,
        switched: begin,
        answered: end,
    };
    let (steps, said) = looped(&case, &clock, &plan, 1);
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    let operation = one(&held);
    assert_eq!(held.stands(operation), (left, None, true), "{road}");
    let refused = Said::Refused("Invalid".to_owned());
    assert_eq!(said, [Said::Listed(vec![]), reply, refused], "{road}");
    assert_eq!(held.tasks[0].state, TaskState::Running, "{road}");
    eprintln!(
        "held: {road}: the run is answered {said:?}; the operation stands {left:?}, receipt stored: \
         false, line held: true; claimed {}, started {}, ended with no step {}",
        count.claimed, count.started, count.gone
    );
    confirmed_at_a_wake(road, &case, &clock, operation);
    case.finish();
}

fn cancelled_in_its_run(road: &str, bend: Bend, left: OperationState) {
    let (case, clock) = publishing(&format!("serve-held-{road}-cancel"), &["a"]);
    let (begin, end) = lock(&case.layout());
    let cancel = cancels(&case, &clock);
    let answered: Switch = Arc::new(move || {
        end();
        cancel();
    });
    let plan = Plan {
        bend,
        then: Then::Finish,
        switched: begin,
        answered,
    };
    let (steps, said) = looped(&case, &clock, &plan, AWAY);
    let count = passes(&steps);
    let ends: Vec<EndCause> = steps
        .iter()
        .filter_map(|step| match step {
            Stepped::Passed(pass) => match pass.did {
                PassKind::Ended(cause) => Some(cause),
                _ => None,
            },
            _ => None,
        })
        .collect();
    eprintln!(
        "held: {road}: cancelled inside its run: the run is answered {said:?} and ends {ends:?}; \
         claimed {}, started {}",
        count.claimed, count.started
    );
    assert_eq!((count.claimed, count.started), (1, 1), "{road}: {said:?}");
    assert_eq!(ends.len(), 1, "{road}: one run, ended once");
    unconfirmed_for_good(road, &case, &clock, left, count.claimed - 1);
    case.finish();
}

#[test]
fn a_dropped_answer_leaves_the_operation_unknown_until_the_next_wake() {
    let reply = Said::Effect(OperationState::Unknown);
    left_open("dropped", Bend::Dropped, OperationState::Unknown, reply);
}

#[test]
fn a_dropped_answer_behind_a_cancel_stays_unknown() {
    cancelled_in_its_run("dropped", Bend::Dropped, OperationState::Unknown);
}

#[test]
fn a_refused_outcome_commit_leaves_the_operation_dispatched_until_the_next_wake() {
    let reply = Said::Refused("OutcomeUnknown".to_owned());
    left_open("locked", Bend::Switched, OperationState::Dispatched, reply);
}

#[test]
fn a_refused_outcome_commit_behind_a_cancel_stays_dispatched() {
    cancelled_in_its_run("locked", Bend::Switched, OperationState::Dispatched);
}

#[test]
fn a_run_that_asks_again_confirms_a_dispatched_operation_and_keeps_an_unknown_one() {
    let rows = [
        ("dropped", Bend::Dropped, OperationState::Unknown),
        ("locked", Bend::Switched, OperationState::Confirmed),
    ];
    for (road, bend, ends) in rows {
        let (case, clock) = publishing(&format!("serve-held-{road}-again"), &["a"]);
        let (begin, end) = lock(&case.layout());
        let plan = Plan {
            bend,
            then: Then::Again,
            switched: begin,
            answered: end,
        };
        let (_, said) = looped(&case, &clock, &plan, 1);
        let held = Held::read(&case, &clock);
        let operation = one(&held);
        assert_eq!(said.last(), Some(&Said::Effect(ends)), "{road}: {said:?}");
        assert_eq!(held.stands(operation).0, ends, "{road}");
        eprintln!(
            "held: {road}: a run that asks the same effect again is answered {said:?}; the operation \
             stands {ends:?}, receipt stored: {}",
            held.operations[0].receipt.is_some()
        );
        case.finish();
    }
}

#[test]
fn child() {
    let Some(role) = kill::role() else {
        return;
    };
    let layout = Layout::new(&kill::dir()).expect("the case root resolves");
    let clock = StoreClock::at(START);
    let opened = opened(&layout, &clock, true);
    if let Some(spec) = role.strip_prefix(FULL) {
        return full_child(&layout, &clock, opened, spec);
    }
    if let Some(spec) = role.strip_prefix(TORN) {
        return torn_child(&layout, &clock, opened, spec);
    }
    if role == LIMITED {
        let plan = Plan::straight();
        let (steps, said) = looped_over(&layout, &clock, opened, &plan, LIMITED_ROUNDS);
        let count = passes(&steps);
        kill::report(&format!(
            "claimed {}, started {}, not started {}, ended with no step {}; answered {said:?}",
            count.claimed, count.started, count.not_started, count.gone
        ));
        return;
    }
    let role = role.strip_prefix("kill ").expect("a kill role");
    let then = match role {
        "appended" => Then::Exit,
        "stepped" => Then::Stepped,
        other => panic!("the role {other} names no point"),
    };
    let plan = Plan::of(Bend::Killed, then);
    let _ = looped_over(&layout, &clock, opened, &plan, 4);
    panic!("the child's loop returned before its point");
}

const LIMITED: &str = "limit";
const LIMITED_ROUNDS: usize = RESTART_BOUND as usize + 4;

/// If a claim at wait `w` brings a task to `RESTART_BOUND`, the tests expect its next claim at
/// `w + REST_WAITS`.
const REST_WAITS: usize = 11;
const LIMIT: usize = 16 * 1024 * 1024;
const FITS: usize = 100;
const ZEROS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn sink_line(key: &str, payload: &str, hash: &str, ordinal: usize) -> String {
    format!(
        "{{\"key\":\"{key}\",\"destination\":\"{}\",\"payload\":\"{payload}\",\"payload_hash\":\"{hash}\",\
         \"receipt\":\"line-{ordinal}\"}}\n",
        hex(DESTINATION.as_bytes())
    )
}

fn append_to_sink(case: &Case, bytes: &[u8]) {
    append_to(&case.layout(), bytes);
}

fn append_to(layout: &Layout, bytes: &[u8]) {
    let sink = layout.data().join(SINK);
    let mut file = std::fs::OpenOptions::new().append(true).open(sink);
    let file = file.as_mut().expect("the sink's file opens");
    file.write_all(bytes).expect("the bytes are appended");
    file.sync_data().expect("the append is synced");
}

#[test]
fn a_file_size_limit_inside_the_sinks_line_rests_the_task_and_the_repaired_line_ends_it_done() {
    let (case, clock) = publishing("serve-held-limit", &["a"]);
    let empty = sink_line(ZEROS, "", ZEROS, 1).len();
    let fill = "0".repeat(LIMIT - FITS - empty);
    append_to_sink(&case, sink_line(ZEROS, &fill, ZEROS, 1).as_bytes());
    let script = format!(
        "trap '' XFSZ; ulimit -f {} || exit 1; exec \"$@\"",
        LIMIT / 512
    );
    let exe = std::env::current_exe().expect("the test binary's path");
    let child = Process::new("sh")
        .args(["-c", &script, "sh"])
        .arg(exe)
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", LIMITED)
        .env("TOD_KILL_DIR", case.root())
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .stdin(Stdio::null())
        .output()
        .expect("the case runs under a file-size limit");
    let out = String::from_utf8_lossy(&child.stdout);
    let err = String::from_utf8_lossy(&child.stderr);
    assert!(
        child.status.success(),
        "the child under the limit: {out}\n{err}"
    );
    let report = out.lines().find(|line| line.starts_with(TOKEN));
    let report = report.expect("the child's report").to_owned();
    clock.advance(LIMITED_ROUNDS as u64 * TERM);
    let held = Held::read(&case, &clock);
    let operation = one(&held);
    let unknown = (OperationState::Unknown, None, false);
    assert_eq!(held.stands(operation), unknown, "{report}");
    assert_eq!((held.sink.len(), held.lines()), (LIMIT, 1), "{report}");
    let partial = &held.sink[LIMIT - FITS..];
    assert!(partial.starts_with(key_prefix(operation).as_bytes()));
    let task = &held.tasks[0];
    let stood = (task.state, task.grants_since_step);
    assert_eq!(stood, (TaskState::Running, RESTART_BOUND), "{report}");
    let lines = status(&case, &clock);
    let health = support::status(&case.layout()).0;
    eprintln!(
        "held: limit: the sink's own append stops {FITS} bytes into its line at a file size of {LIMIT} \
         bytes; behind {LIMITED_ROUNDS} lease terms: {report}; the operation Unknown, the task Running \
         with {} grants; status alerts: restarts {}; the health file reads {health}",
        task.grants_since_step,
        alerts(&lines, "restarts")
    );
    assert_eq!(alerts(&lines, "restarts"), 1, "{lines:?}");
    let hash = hex(held.operations[0].payload_hash.as_bytes());
    let whole = sink_line(&hex(operation.as_bytes()), &hex(PAYLOAD), &hash, 2);
    append_to_sink(&case, &whole.as_bytes()[FITS..]);
    let (steps, later) = looped(&case, &clock, &Plan::straight(), RESTART_BOUND as usize);
    let (fresh, held) = (passes(&steps), Held::read(&case, &clock));
    eprintln!(
        "held: limit: behind the repair and {} lease terms more: claims behind waits {:?}, started {}, \
         finished {}; runs answered {later:?}; the operation {:?}; the task {:?} with {} grants",
        RESTART_BOUND,
        claim_waits(&steps),
        fresh.started,
        fresh.finished,
        held.stands(operation),
        held.tasks[0].state,
        held.tasks[0].grants_since_step
    );
    let confirmed = (OperationState::Confirmed, Some("line-2".to_owned()), true);
    assert_eq!(held.stands(operation), confirmed, "behind the repair");
    let rested = RESTART_BOUND as usize - 1 + REST_WAITS - LIMITED_ROUNDS;
    assert_eq!(claim_waits(&steps), [rested], "the claim behind the rest");
    assert_eq!((fresh.started, fresh.finished), (1, 1));
    assert_eq!(held.tasks[0].state, TaskState::Done);
    assert_eq!(held.lines(), 2, "the sink's lines");
    case.finish();
}

fn killed_behind_the_append(case: &Case, clock: &StoreClock) -> OperationId {
    killed_in(case, clock, "kill appended")
}

fn killed_in(case: &Case, clock: &StoreClock, role: &str) -> OperationId {
    let exe = std::env::current_exe().expect("the test binary's path");
    let mut command = Process::new(exe);
    command
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", role)
        .env("TOD_KILL_DIR", case.root())
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = support::Child::start(command, role);
    let report = format!("{TOKEN}{APPENDED}");
    assert_eq!(child.line(support::OUT, TOKEN), report);
    let ran = child.kill();
    assert_eq!(ran.status.signal(), Some(9), "SIGKILL ended the child");
    let held = Held::read(case, clock);
    let operation = one(&held);
    let open = (OperationState::Dispatched, None, true);
    assert_eq!(held.stands(operation), open, "behind the kill");
    assert_eq!(held.tasks[0].state, TaskState::Running, "behind the kill");
    eprintln!(
        "held: killed: behind a kill between the sink's append and the outcome commit the operation \
         stands Dispatched, receipt stored: false, line held: true; the task Running"
    );
    operation
}

#[test]
fn a_kill_behind_the_append_leaves_the_operation_dispatched_until_the_next_wake() {
    let (case, clock) = publishing("serve-held-killed-control", &["a"]);
    let operation = killed_behind_the_append(&case, &clock);
    confirmed_at_a_wake("killed", &case, &clock, operation);
    case.finish();
}

#[test]
fn a_kill_behind_the_append_leaves_one_operation_open_among_three_tasks() {
    let (case, clock) = publishing("serve-held-killed-three", &["a", "b", "c"]);
    let operation = killed_behind_the_append(&case, &clock);
    let held = Held::read(&case, &clock);
    assert_eq!((held.tasks.len(), held.lines()), (3, 1), "behind the kill");
    let (steps, said) = looped(&case, &clock, &Plan::of(Bend::Straight, Then::Finish), 4);
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    let confirmed = (OperationState::Confirmed, Some(LINE.to_owned()), true);
    assert_eq!(held.stands(operation), confirmed, "{said:?}");
    let done = |task: &&Task| task.state == TaskState::Done;
    let ended = (held.tasks.iter().filter(done).count(), held.lines());
    assert_eq!(ended, (3, 3), "{said:?}");
    eprintln!(
        "held: killed: among 3 bound tasks the kill leaves 1 operation row and 1 line; the next start \
         claims {} and finishes {}, and the sink holds {} lines",
        count.claimed,
        count.finished,
        held.lines()
    );
    case.finish();
}

fn micros(spans: &mut [Duration]) -> (u128, u128) {
    spans.sort_unstable();
    let last = spans.last().expect("a span");
    (spans[spans.len() / 2].as_micros(), last.as_micros())
}

#[test]
fn the_window_behind_the_append_is_the_outcome_commit() {
    const SENDS: usize = 64;
    let ids: Vec<String> = (0..SENDS).map(|n| format!("w{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let (case, clock) = publishing("serve-held-window", &ids);
    let stamps: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let seen = Arc::clone(&stamps);
    let stamp: Switch = Arc::new(move || {
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Instant::now());
    });
    let plan = Plan {
        bend: Bend::Straight,
        then: Then::Finish,
        switched: Arc::clone(&stamp),
        answered: stamp,
    };
    let began = Instant::now();
    let (steps, _) = looped(&case, &clock, &plan, 2);
    let whole = began.elapsed();
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    assert_eq!((count.finished, held.lines()), (SENDS, SENDS));
    let stamps = taken(&stamps);
    assert_eq!(
        stamps.len(),
        3 * SENDS,
        "an entry, a return and an answer a send"
    );
    let mut appends: Vec<Duration> = stamps.chunks(3).map(|at| at[1] - at[0]).collect();
    let mut commits: Vec<Duration> = stamps.chunks(3).map(|at| at[2] - at[1]).collect();
    let behind: Duration = commits.iter().sum();
    let (append, commit) = (micros(&mut appends), micros(&mut commits));
    eprintln!(
        "held: window: over {SENDS} sends the sink's append took a median of {} us (greatest {}), and \
         the outcome commit behind it a median of {} us (greatest {}); the {SENDS} windows sum to {} us \
         of the loop's {} us",
        append.0,
        append.1,
        commit.0,
        commit.1,
        behind.as_micros(),
        whole.as_micros()
    );
    case.finish();
}

#[test]
fn a_kill_behind_the_append_of_a_stepped_task_and_a_cancel_stay_dispatched() {
    let (case, clock) = publishing("serve-held-stepped-cancel", &["a"]);
    killed_in(&case, &clock, "kill stepped");
    let held = Held::read(&case, &clock);
    let pending = held.events.len() - held.handled();
    assert_eq!(
        (held.handled(), pending),
        (1, 0),
        "the step handled the event"
    );
    let line = cancel(case.root(), &clock);
    assert!(line.trim_end().ends_with("state=cancelled"), "{line}");
    let (steps, said) = looped(&case, &clock, &Plan::straight(), AWAY);
    assert!(said.is_empty(), "{said:?}");
    let claims = passes(&steps).claimed;
    unconfirmed_for_good("stepped", &case, &clock, OperationState::Dispatched, claims);
    case.finish();
}

#[test]
fn a_kill_behind_the_append_and_a_cancel_stay_dispatched() {
    let (case, clock) = publishing("serve-held-killed-cancel", &["a"]);
    killed_behind_the_append(&case, &clock);
    let line = cancel(case.root(), &clock);
    assert!(line.trim_end().ends_with("state=cancelled"), "{line}");
    let (steps, said) = looped(&case, &clock, &Plan::straight(), AWAY);
    assert!(said.is_empty(), "{said:?}");
    let claims = passes(&steps).claimed;
    unconfirmed_for_good("killed", &case, &clock, OperationState::Dispatched, claims);
    case.finish();
}

#[test]
fn a_parked_task_keeps_its_held_write_unconfirmed_until_its_wait_settles() {
    let (case, clock) = publishing("serve-held-parked", &["a"]);
    let plan = Plan::of(Bend::Dropped, Then::Park);
    let rounds = usize::try_from(PARK_TERMS).expect("a count of rounds") - 1;
    let (steps, said) = looped(&case, &clock, &plan, rounds);
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    let operation = one(&held);
    let unknown = Said::Effect(OperationState::Unknown);
    assert_eq!(said, [Said::Listed(vec![]), unknown, Said::Stepped]);
    let open = (OperationState::Unknown, None, true);
    assert_eq!(held.stands(operation), open, "inside the park");
    assert_eq!(held.tasks[0].state, TaskState::Waiting);
    assert_eq!((count.claimed, count.parked), (1, 1));
    eprintln!(
        "held: parked: behind {rounds} lease terms ({} ms) of a park the operation stands Unknown, \
         receipt stored: false, line held: true; claimed {}, parked {}",
        rounds as u64 * TERM,
        count.claimed,
        count.parked
    );
    let (steps, said) = looped(&case, &clock, &Plan::straight(), 4);
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    let confirmed = (OperationState::Confirmed, Some(LINE.to_owned()), true);
    assert_eq!(held.stands(operation), confirmed, "{said:?}");
    eprintln!(
        "held: parked: the wake behind the wait's deadline confirms: claimed {}, the run is answered \
         {said:?}, the task {:?}",
        count.claimed, held.tasks[0].state
    );
    case.finish();
}

fn alerts(lines: &[String], kind: &str) -> usize {
    let prefix = format!("alert kind={kind} ");
    let of_kind = |line: &&String| line.starts_with(&prefix);
    lines.iter().filter(of_kind).count()
}

#[test]
fn a_partial_line_in_the_sink_rests_both_tasks_and_the_repaired_line_ends_them_done() {
    let (case, clock) = publishing("serve-held-partial", &["a", "b"]);
    let bound = RESTART_BOUND as usize;
    let plan = Plan::of(Bend::Partial, Then::Exit);
    let (steps, said) = looped(&case, &clock, &plan, bound + 4);
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    assert_eq!(held.operations.len(), 2, "{:?}", held.operations);
    let opens = |row: &&Operation| held.sink.starts_with(key_prefix(row.id).as_bytes());
    let torn = held
        .operations
        .iter()
        .find(opens)
        .expect("the partial line's operation");
    let other = held.operations.iter().find(|row| row.id != torn.id);
    let other = other.expect("the second task's operation");
    assert_eq!(held.lines(), 0, "the sink holds a partial line alone");
    assert_eq!(held.stands(torn.id), (OperationState::Unknown, None, false));
    assert_eq!(
        held.stands(other.id),
        (OperationState::Dispatched, None, false)
    );
    let at_bound =
        |task: &Task| task.state == TaskState::Running && task.grants_since_step >= RESTART_BOUND;
    assert!(at_bound(held.task(torn.task)), "{:?}", held.task(torn.task));
    let lines = status(&case, &clock);
    let health = support::status(&case.layout()).0;
    let unknowns = said.iter().filter(|said| matches!(said, Said::Refused(_)));
    eprintln!(
        "held: partial: behind {} lease terms the partial line's task stands at the bound ({} grants, \
         operation Unknown), the second task {:?} with {} grants (operation Dispatched, 0 lines); \
         claimed {}, started {}, not started {}, ended with no step {}; refusals answered to runs: {}; \
         status alerts: restarts {}; the health file reads {health}; the sink holds {} bytes and {} lines",
        bound + 4,
        held.task(torn.task).grants_since_step,
        held.task(other.task).state,
        held.task(other.task).grants_since_step,
        count.claimed,
        count.started,
        count.not_started,
        count.gone,
        unknowns.count(),
        alerts(&lines, "restarts"),
        held.sink.len(),
        held.lines()
    );
    assert_eq!(
        count.not_started,
        bound - 1,
        "the wakes that end at the lookup"
    );
    let rest = format!(
        "{}\",\"payload\":\"{}\",\"payload_hash\":\"{}\",\"receipt\":\"{LINE}\"}}\n",
        hex(DESTINATION.as_bytes()),
        hex(PAYLOAD),
        hex(torn.payload_hash.as_bytes()),
    );
    let sink = case.layout().data().join(SINK);
    let mut file = std::fs::OpenOptions::new().append(true).open(sink);
    let file = file.as_mut().expect("the sink's file opens");
    file.write_all(rest.as_bytes()).expect("the line's rest");
    file.sync_data().expect("the repair is synced");
    let later_rounds = bound + 12;
    let (steps, later) = looped(&case, &clock, &Plan::straight(), later_rounds);
    let (fresh, held) = (passes(&steps), Held::read(&case, &clock));
    let states: Vec<TaskState> = held.tasks.iter().map(|task| task.state).collect();
    eprintln!(
        "held: partial: behind the repair and {later_rounds} lease terms more: claims behind waits {:?}, \
         started {}, finished {}; runs answered {later:?}; the partial line's operation {:?}, the other \
         {:?}; the tasks {states:?}; the sink holds {} lines",
        claim_waits(&steps),
        fresh.started,
        fresh.finished,
        held.stands(torn.id),
        held.stands(other.id),
        held.lines()
    );
    let confirmed = (OperationState::Confirmed, Some(LINE.to_owned()), true);
    assert_eq!(held.stands(torn.id), confirmed, "behind the repair");
    let second = (OperationState::Confirmed, Some("line-2".to_owned()), true);
    assert_eq!(held.stands(other.id), second, "behind the repair");
    let rested = bound - 1 + REST_WAITS - (bound + 4);
    let claims = [rested, rested, rested + REST_WAITS];
    assert_eq!(
        claim_waits(&steps),
        claims,
        "the second task sends, rests again and finishes"
    );
    assert_eq!((fresh.started, fresh.finished), (3, 2));
    assert_eq!(states, [TaskState::Done; 2]);
    assert_eq!(held.lines(), 2, "the sink's lines");
    case.finish();
}

fn wired_root(name: &str) -> (Case, StoreClock) {
    let (case, clock) = (Case::new(name), StoreClock::at(START));
    let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
    assert_eq!(unwired_entry(support::line(), case.root(), host), 0);
    support::append(&case.layout(), &["a"]);
    (case, clock)
}

fn stored(case: &Case, clock: &StoreClock, kind: RecordKind) -> usize {
    let records = support::open_records(&case.layout(), clock);
    support::rows(&records, kind).len()
}

fn claim_waits(steps: &[Stepped]) -> Vec<usize> {
    let (mut waits, mut found) = (0, Vec::new());
    for step in steps {
        if matches!(step, Stepped::Passed(pass) if pass.did == PassKind::Claimed) {
            found.push(waits);
        }
        waits += usize::from(step.idle());
    }
    found
}

struct Denied {
    count: Passes,
    claims: Vec<usize>,
    said: Vec<Said>,
    held: Held,
    lines: Vec<String>,
    waits: usize,
    entries: usize,
}

fn denied_as_wired(name: &str, then: Then, rounds: usize) -> Denied {
    let (case, clock) = wired_root(name);
    let wired = support::wired(&case, &clock);
    let plan = Plan::of(Bend::Straight, then);
    let (steps, said) = looped_over(&case.layout(), &clock, wired.opened, &plan, rounds);
    let found = Denied {
        count: passes(&steps),
        claims: claim_waits(&steps),
        said,
        held: Held::read(&case, &clock),
        lines: status(&case, &clock),
        waits: stored(&case, &clock, RecordKind::Wait),
        entries: stored(&case, &clock, RecordKind::TraceEntry),
    };
    let task = &found.held.tasks[0];
    let refusals = |word: &str| {
        let refused = Said::Refused(word.to_owned());
        found.said.iter().filter(|said| **said == refused).count()
    };
    eprintln!(
        "held: denied, the run program {then:?}: behind {rounds} lease terms: claims behind waits {:?}, started \
         {}, parked {}, ended with no step {}, not started {}; runs answered Denied {}, Invalid {}, Stepped \
         {}; the task {:?} with the count {}, events handled {}, operation rows {} ({:?}), the sink {} \
         bytes, wait rows {}, trace entries {}; status alerts: restarts {}, pending {}; {:?}",
        found.claims,
        found.count.started,
        found.count.parked,
        found.count.gone,
        found.count.not_started,
        refusals("Denied"),
        refusals("Invalid"),
        found
            .said
            .iter()
            .filter(|said| **said == Said::Stepped)
            .count(),
        task.state,
        task.grants_since_step,
        found.held.handled(),
        found.held.operations.len(),
        found
            .held
            .operations
            .iter()
            .map(|row| row.state)
            .collect::<Vec<_>>(),
        found.held.sink.len(),
        found.waits,
        found.entries,
        alerts(&found.lines, "restarts"),
        alerts(&found.lines, "pending"),
        found.lines,
    );
    case.finish();
    found
}

#[test]
fn a_run_that_parks_behind_its_denied_effect_wakes_at_each_deadline() {
    let parks = 3;
    let rounds = parks * usize::try_from(PARK_TERMS).expect("a count of rounds") + 4;
    let found = denied_as_wired("serve-held-denied-parks", Then::Park, rounds);
    assert_eq!(found.claims, vec![0, 20, 40, 60], "one wake a park");
    let ended = (found.count.started, found.count.parked, found.count.gone);
    assert_eq!(ended, (parks + 1, parks + 1, 0), "{:?}", found.said);
    let task = &found.held.tasks[0];
    assert_eq!(
        (task.state, task.grants_since_step),
        (TaskState::Waiting, 0)
    );
    assert_eq!(found.held.operations.len(), 1);
    assert_eq!(found.held.operations[0].state, OperationState::Intended);
    assert!(found.held.sink.is_empty(), "the sink holds bytes");
    assert_eq!((found.waits, found.held.handled()), (parks + 1, 1));
    let alert = |line: &&String| line.starts_with("alert ");
    assert_eq!(
        found.lines.iter().filter(alert).count(),
        0,
        "{:?}",
        found.lines
    );
}

#[test]
fn a_run_that_handles_its_event_and_leaves_its_denied_effect_ends_at_the_bound() {
    let rounds = RESTART_BOUND as usize + 5;
    let found = denied_as_wired("serve-held-denied-steps", Then::Stepped, rounds);
    let bound = RESTART_BOUND as usize;
    assert_eq!(found.claims, (0..=bound).collect::<Vec<usize>>());
    let ended = (found.count.started, found.count.gone);
    assert_eq!(ended, (bound + 1, bound + 1), "{:?}", found.said);
    let task = &found.held.tasks[0];
    let stood = (task.state, task.grants_since_step);
    assert_eq!(stood, (TaskState::Running, RESTART_BOUND));
    assert_eq!(found.held.operations.len(), 1);
    assert_eq!(found.held.operations[0].state, OperationState::Intended);
    assert!(found.held.sink.is_empty(), "the sink holds bytes");
    assert_eq!((found.waits, found.held.handled()), (0, 1));
    let alerts = (
        alerts(&found.lines, "restarts"),
        alerts(&found.lines, "pending"),
    );
    assert_eq!(alerts, (1, 0), "{:?}", found.lines);
}

fn put_grant(layout: &Layout, clock: &StoreClock, granted: bool) {
    put_scope(layout, clock, granted, false);
}

fn put_scope(layout: &Layout, clock: &StoreClock, granted: bool, wide: bool) {
    let records = support::open_records(layout, clock);
    let key = Key::Scope(support::registered(&records));
    let row = records.get(&key).expect("the scope reads");
    let row = row.expect("the registered scope's row");
    let version = row.version();
    let Record::Scope(mut scope) = row.into_record() else {
        panic!("a row of another kind under a scope key");
    };
    let reads = Authority::empty().with_read(scope.compartment);
    let reads = if wide {
        reads.with_read(CompartmentId::of(ScopeId::STORE))
    } else {
        reads
    };
    scope.authority = if granted {
        reads.with_publish(destination())
    } else {
        reads
    };
    let put = Transaction::new().put(Record::Scope(scope), Expect::Version(version));
    records.commit(put).expect("the scope's put commits");
}

struct Granted {
    count: Passes,
    claims: Vec<usize>,
    said: Vec<Said>,
    held: Held,
    lines: Vec<String>,
    sent: Option<usize>,
}

impl Granted {
    fn answered(&self, said: &Said) -> usize {
        self.said.iter().filter(|found| *found == said).count()
    }

    fn task(&self) -> &Task {
        &self.held.tasks[0]
    }

    fn operations(&self) -> Vec<(OperationState, Option<String>)> {
        let receipt = |row: &Operation| row.receipt.as_ref().map(|found| found.as_str().to_owned());
        let rows = self.held.operations.iter();
        rows.map(|row| (row.state, receipt(row))).collect()
    }

    fn alerts(&self) -> (usize, usize) {
        (
            alerts(&self.lines, "restarts"),
            alerts(&self.lines, "pending"),
        )
    }
}

#[derive(Clone, Default)]
struct Reading {
    key: Option<Key>,
    wide: bool,
}

fn granted_over(
    case: &Case,
    clock: &StoreClock,
    then: Then,
    rounds: usize,
    grants: &[(usize, bool)],
) -> Granted {
    granted_reading(case, clock, then, rounds, grants, &Reading::default())
}

/// The hook samples the sink before applying grants for wait `n`, so `sent` records `n - 1` when the hook
/// first observes bytes in the sink.
fn granted_reading(
    case: &Case,
    clock: &StoreClock,
    then: Then,
    rounds: usize,
    grants: &[(usize, bool)],
    reading: &Reading,
) -> Granted {
    let wired = support::wired(case, clock);
    let plan = Plan::of(Bend::Straight, then);
    let first: Arc<Mutex<Option<usize>>> = Arc::default();
    let (layout, at, seen) = (case.layout(), clock.clone(), Arc::clone(&first));
    let (sink, puts, wide) = (layout.data().join(SINK), grants.to_vec(), reading.wide);
    let hook: Hook = Arc::new(move |waits| {
        let filled = std::fs::metadata(&sink).is_ok_and(|file| file.len() > 0);
        let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        if filled && seen.is_none() {
            *seen = Some(waits - 1);
        }
        for (_, granted) in puts.iter().filter(|(wait, _)| *wait == waits) {
            put_scope(&layout, &at, *granted, wide);
        }
    });
    let (layout, reads) = (case.layout(), reading.key.clone());
    let (steps, said) = looped_hooked(&layout, clock, wired.opened, &plan, rounds, hook, reads);
    let sent = *first.lock().unwrap_or_else(PoisonError::into_inner);
    let found = Granted {
        count: passes(&steps),
        claims: claim_waits(&steps),
        said,
        held: Held::read(case, clock),
        lines: status(case, clock),
        sent,
    };
    let task = found.task();
    eprintln!(
        "held: granted: the run program {then:?}, the scope's row put at (wait, granted) {grants:?}: behind \
         {rounds} lease terms: claims behind waits {:?}, started {}, parked {}, finished {}, ended with no \
         step {}; runs answered Denied {}, Effect(Confirmed) {}, Stepped {}; first bytes in the sink behind \
         wait {:?}, the sink {} lines; operations {:?}; the task {:?} with the count {}, exposed {}, \
         read_private {}; events handled {}; status alerts: restarts {}, pending {}; {:?}",
        found.claims,
        found.count.started,
        found.count.parked,
        found.count.finished,
        found.count.gone,
        found.answered(&Said::Refused("Denied".to_owned())),
        found.answered(&Said::Effect(OperationState::Confirmed)),
        found.answered(&Said::Stepped),
        found.sent,
        found.held.lines(),
        found.operations(),
        task.state,
        task.grants_since_step,
        task.exposed,
        task.read_private,
        found.held.handled(),
        found.alerts().0,
        found.alerts().1,
        found.lines,
    );
    found
}

fn granted_as_wired(name: &str, then: Then, rounds: usize, grants: &[(usize, bool)]) -> Granted {
    let (case, clock) = wired_root(name);
    let found = granted_over(&case, &clock, then, rounds, grants);
    case.finish();
    found
}

const SENT: (OperationState, Option<&str>) = (OperationState::Confirmed, Some(LINE));

fn sent_once_and_done(found: &Granted, behind: usize) {
    assert_eq!(found.sent, Some(behind), "{:?}", found.said);
    assert_eq!(found.held.lines(), 1, "the sink's lines");
    let operations = found.operations();
    let stood: Vec<_> = operations
        .iter()
        .map(|(state, receipt)| (*state, receipt.as_deref()))
        .collect();
    assert_eq!(stood, [SENT], "{:?}", found.said);
    assert_eq!(found.task().state, TaskState::Done, "{:?}", found.said);
    let alert = |line: &&String| line.starts_with("alert ");
    let printed = found.lines.iter().filter(alert).count();
    assert_eq!(printed, 0, "{:?}", found.lines);
}

fn held_at_the_bound(found: &Granted) {
    assert_eq!(found.sent, None, "{:?}", found.said);
    assert!(found.held.sink.is_empty(), "the sink holds bytes");
    assert_eq!(found.operations(), [(OperationState::Intended, None)]);
    let task = found.task();
    let stood = (task.state, task.grants_since_step);
    assert_eq!(stood, (TaskState::Running, RESTART_BOUND));
    assert_eq!(found.alerts().0, 1, "{:?}", found.lines);
}

#[test]
fn a_grant_ahead_of_the_bound_sends_once_and_the_refused_finish_passes() {
    for at in [1, RESTART_BOUND as usize - 1] {
        let name = format!("serve-held-grant-finish-{at}");
        let found = granted_as_wired(&name, Then::Finish, 12, &[(at, true)]);
        assert_eq!(found.claims, (0..=at).collect::<Vec<usize>>());
        sent_once_and_done(&found, at);
    }
}

#[test]
fn a_grant_behind_the_bound_reaches_the_wake_behind_the_rest_of_a_task_whose_finish_was_refused() {
    let bound = RESTART_BOUND as usize;
    let (rounds, at) = (bound + 20, bound);
    let name = "serve-held-grant-finish-late";
    let found = granted_as_wired(name, Then::Finish, rounds, &[(at, true)]);
    let rested = bound - 1 + REST_WAITS;
    let claims: Vec<usize> = (0..bound).chain([rested]).collect();
    assert_eq!(found.claims, claims);
    sent_once_and_done(&found, rested);
}

#[test]
fn a_grant_inside_a_park_sends_at_the_parks_deadline() {
    let park = usize::try_from(PARK_TERMS).expect("a count of rounds");
    let name = "serve-held-grant-park";
    let found = granted_as_wired(name, Then::ParkOrFinish, park + 4, &[(3, true)]);
    assert_eq!(found.claims, vec![0, park]);
    sent_once_and_done(&found, park);
}

#[test]
fn a_grant_reaches_a_continuing_run_ahead_of_the_bound_and_the_run_behind_the_rest() {
    let bound = RESTART_BOUND as usize;
    for at in [3, bound] {
        let name = format!("serve-held-grant-steps-{at}");
        let found = granted_as_wired(&name, Then::StepOrFinish, bound + 4, &[(at, true)]);
        assert_eq!(found.claims, (0..=at).collect::<Vec<usize>>());
        sent_once_and_done(&found, at);
    }
    let (rounds, at) = (bound + 21, bound + 1);
    let name = "serve-held-grant-steps-late";
    let late = granted_as_wired(name, Then::StepOrFinish, rounds, &[(at, true)]);
    let rested = bound + REST_WAITS;
    let claims: Vec<usize> = (0..=bound).chain([rested]).collect();
    assert_eq!(late.claims, claims);
    sent_once_and_done(&late, rested);
}

#[test]
fn a_grant_taken_back_ahead_of_the_wake_sends_nothing() {
    let park = usize::try_from(PARK_TERMS).expect("a count of rounds");
    let puts = [(3, true), (park - 1, false)];
    let name = "serve-held-grant-back";
    let found = granted_as_wired(name, Then::ParkOrFinish, park + 4, &puts);
    assert_eq!(found.claims, vec![0, park]);
    assert_eq!(found.sent, None, "{:?}", found.said);
    assert_eq!(found.operations(), [(OperationState::Intended, None)]);
    assert_eq!(found.task().state, TaskState::Waiting);
    let puts = [(2, true), (2, false)];
    for then in [Then::Finish, Then::StepOrFinish] {
        let name = format!("serve-held-grant-back-{then:?}");
        let found = granted_as_wired(&name, then, 6, &puts);
        assert_eq!(found.claims, (0..6).collect::<Vec<usize>>());
        assert_eq!(found.sent, None, "{:?}", found.said);
        assert_eq!(found.operations(), [(OperationState::Intended, None)]);
        assert_eq!(found.task().state, TaskState::Running);
        let confirmed = Said::Effect(OperationState::Confirmed);
        assert_eq!(found.answered(&confirmed), 0, "{:?}", found.said);
    }
}

#[test]
fn a_grant_taken_back_behind_the_send_leaves_the_operation_confirmed() {
    let puts = [(2, true), (3, false)];
    let found = granted_as_wired("serve-held-grant-again", Then::Again, 8, &puts);
    assert_eq!(found.claims, vec![0, 1, 2, 3]);
    let confirmed = Said::Effect(OperationState::Confirmed);
    assert_eq!(found.answered(&confirmed), 2, "{:?}", found.said);
    sent_once_and_done(&found, 2);
}

#[test]
fn a_grant_sends_nothing_for_a_run_that_asks_its_effect_once() {
    let bound = RESTART_BOUND as usize;
    let name = "serve-held-grant-once";
    let found = granted_as_wired(name, Then::AskOnce, bound + 4, &[(1, true)]);
    assert_eq!(found.claims, (0..bound).collect::<Vec<usize>>());
    let denied = Said::Refused("Denied".to_owned());
    assert_eq!(found.answered(&denied), 1, "{:?}", found.said);
    held_at_the_bound(&found);
}

#[test]
fn the_next_start_refuses_a_root_whose_grant_arrived_inside_a_park() {
    let (case, clock) = wired_root("serve-held-grant-start");
    let found = granted_over(&case, &clock, Then::ParkOrFinish, 6, &[(3, true)]);
    assert_eq!(
        (found.claims.as_slice(), found.sent),
        ([0].as_slice(), None)
    );
    let start = || {
        let host = support::host(&clock, support::done_at_first_wait(), support::no_stops());
        unwired_entry(support::line(), case.root(), host)
    };
    assert_eq!(start(), 1, "a start over the granted root");
    let (status, reason) = support::status(&case.layout());
    let refused = (status.as_str(), reason.as_str());
    assert_eq!(refused, ("unhealthy", Some("stores")));
    let held = Held::read(&case, &clock);
    let stood = (held.tasks[0].state, held.operations[0].state);
    assert_eq!(stood, (TaskState::Waiting, OperationState::Intended));
    assert!(held.sink.is_empty(), "the sink holds bytes");
    put_grant(&case.layout(), &clock, false);
    let again = start();
    let (status, reason) = support::status(&case.layout());
    eprintln!(
        "held: granted: a start over the root whose grant arrived inside a park: exit 1, health \
         unhealthy/stores, the task Waiting, the operation Intended, the sink 0 bytes; with the grant \
         taken back the start exits {again} and the health file reads {status} {reason}"
    );
    assert_eq!(again, 0, "a start with the grant taken back");
    case.finish();
}

#[test]
fn a_grant_admits_no_send_of_a_task_that_read_a_row_of_another_compartment() {
    for wide in [false, true] {
        let (case, clock) = wired_root(&format!("serve-held-grant-reads-{wide}"));
        support::pause(&case.layout(), &clock);
        support::resume(&case.layout(), &clock);
        if wide {
            put_scope(&case.layout(), &clock, false, true);
        }
        let key = Some(Key::Scope(ScopeId::STORE));
        let (reading, rounds) = (Reading { key, wide }, RESTART_BOUND as usize + 4);
        let grants = [(1, true)];
        let found = granted_reading(&case, &clock, Then::Finish, rounds, &grants, &reading);
        let refused = Said::Refused("Read: Denied".to_owned());
        let reads = (found.answered(&Said::Record), found.answered(&refused));
        let task = found.task();
        eprintln!(
            "held: granted: each run reads the row of the store's scope first, the read set holds the \
             store's compartment: {wide}: reads served {}, refused {}; the task exposed {}, \
             read_private {}",
            reads.0, reads.1, task.exposed, task.read_private
        );
        assert!(task.exposed, "a task that the router made holds `exposed`");
        assert_eq!(task.read_private, wide);
        if wide {
            assert_eq!(reads, (RESTART_BOUND as usize, 0), "{:?}", found.said);
            held_at_the_bound(&found);
        } else {
            assert_eq!(reads, (0, 2), "{:?}", found.said);
            sent_once_and_done(&found, 1);
        }
        case.finish();
    }
}

const FULL: &str = "full ";
const TORN: &str = "torn ";
const PAGE_BYTES: usize = 4096;
const FULL_ROUNDS: usize = RESTART_BOUND as usize + 4;

fn fill_volume_but(fill: &std::path::Path, free_pages: usize) {
    let mut file = std::fs::File::create_new(fill).expect("the fill file is made");
    let (page, mut pages) = ([0_u8; PAGE_BYTES], 0_usize);
    while file.write_all(&page).is_ok() {
        pages += 1;
    }
    let kept = pages.checked_sub(free_pages);
    let kept = kept.expect("the volume holds the freed pages");
    let cut = file.set_len((kept * PAGE_BYTES) as u64);
    cut.expect("the fill file is cut");
}

fn length_lines_and_partial(sink: &[u8]) -> (usize, usize, usize) {
    let end = sink.iter().rposition(|&byte| byte == b'\n');
    let end = end.map_or(0, |at| at + 1);
    let lines = sink.iter().filter(|&&byte| byte == b'\n').count();
    (sink.len(), lines, sink.len() - end)
}

fn looked(sink: &FileDestination, operation: &Operation) -> String {
    match sink.lookup(operation) {
        Ok(Some(receipt)) => format!("Some({})", receipt.as_str()),
        Ok(None) => "None".to_owned(),
        Err(error) => format!("{:?} ({})", error.kind(), error.detail()),
    }
}

fn observed(layout: &Layout, root: &std::path::Path, clock: &StoreClock) -> String {
    let held = Held::read_at(layout, clock);
    let sink = FileDestination::open(&layout.data().join(SINK)).expect("the sink opens");
    let mut line = String::new();
    for row in &held.operations {
        let twice = (looked(&sink, row), looked(&sink, row));
        assert_eq!(twice.0, twice.1, "a second lookup answers as the first");
        let receipt = row.receipt.as_ref().map(Receipt::as_str);
        let state = row.state;
        line += &format!(
            "operation {state:?}, receipt {receipt:?}, lookup {}; ",
            twice.0
        );
    }
    for task in &held.tasks {
        let (state, grants) = (task.state, task.grants_since_step);
        line += &format!("task {state:?} with {grants} grants; ");
    }
    let lines = status_at(layout, root, clock);
    let alert = |line: &&String| line.starts_with("alert ");
    let alerts: Vec<&String> = lines.iter().filter(alert).collect();
    let (word, reason) = support::status(layout);
    let (len, whole, partial) = length_lines_and_partial(&held.sink);
    line + &format!(
        "status alerts {alerts:?}; health {word}, reason {reason}; sink {len} bytes, {whole} lines, \
         partial {partial}"
    )
}

fn line_or_panic_text(read: impl FnOnce() -> String) -> String {
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
    caught.unwrap_or_else(|panic| {
        let text = panic.downcast_ref::<String>().cloned();
        let text = text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
        format!("unreadable: {}", text.unwrap_or_default())
    })
}

fn looped_reported(
    name: &str,
    layout: &Layout,
    clock: &StoreClock,
    opened: Opened,
    ready: &dyn Fn(),
) {
    let (records, blobs) = (opened.records.clone(), opened.blobs.clone());
    let (plan, hook): (Plan, Hook) = (Plan::straight(), Arc::new(|_| ()));
    let (status, steps, said) =
        looped_from(layout, clock, opened, &plan, FULL_ROUNDS, hook, None, ready);
    let count = passes(&steps);
    let faults = (records.fault(), blobs.fault());
    kill::report(&format!(
        "{name}: loop status {status} behind {} steps; claimed {}, started {}, not started {}, ended \
         with no step {}, finished {}, idle {}, other {}; answered {said:?}; faults: records {:?}, \
         blobs {:?}",
        steps.len(),
        count.claimed,
        count.started,
        count.not_started,
        count.gone,
        count.finished,
        count.idle,
        count.other,
        faults.0,
        faults.1
    ));
}

fn full_child(layout: &Layout, clock: &StoreClock, opened: Opened, spec: &str) {
    let numbers = spec.split(' ').map(str::parse::<usize>);
    let numbers: Vec<usize> = numbers.map(|number| number.expect("a number")).collect();
    let [len, free, offset] = numbers[..] else {
        panic!("the role {spec} names three numbers");
    };
    PAYLOAD_LEN.store(len, Ordering::SeqCst);
    let root = kill::dir();
    let arrivals = std::env::var("TOD_FULL_ARRIVALS");
    let arrivals = arrivals.map_or(1, |count| count.parse::<usize>().expect("a count"));
    let ids: Vec<String> = (0..arrivals).map(|at| format!("a{at}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    support::append(layout, &ids);
    if offset > 0 {
        let empty = sink_line(ZEROS, "", ZEROS, 1).len();
        let fill = "0".repeat(offset - empty);
        append_to(layout, sink_line(ZEROS, &fill, ZEROS, 1).as_bytes());
    }
    let fill = root.join("fill");
    looped_reported("full", layout, clock, opened, &|| {
        fill_volume_but(&fill, free);
    });
    let words = |name: &str| {
        let health = std::fs::read_to_string(layout.health()).expect("the health file reads");
        let new = std::fs::metadata(layout.health_new()).map(|file| file.len());
        let sink = std::fs::read(layout.data().join(SINK)).expect("the sink reads");
        let (len, lines, partial) = length_lines_and_partial(&sink);
        kill::report(&format!(
            "{name}: the health file: {}; health.json.new: {:?}; sink {len} bytes, {lines} lines, \
             partial {partial}; this process {}",
            health.trim_end(),
            new.ok(),
            std::process::id()
        ));
    };
    words("behind the loop");
    let entered = |name: &str| {
        let (moved, mut waits) = (clock.clone(), 0);
        let wait: Wait = Box::new(move |_| {
            waits += 1;
            moved.advance(TERM);
            if waits >= FULL_ROUNDS {
                Woke::Done
            } else {
                Woke::Again
            }
        });
        let host = support::host(clock, wait, support::no_stops());
        let status = unwired_entry(support::line(), &root, host);
        words(&format!("{name}: status {status}"));
    };
    let rest = root.join("rest");
    fill_volume_but(&rest, 0);
    entered("a start with no free page");
    std::fs::remove_file(&rest).expect("the second fill file is removed");
    for start in 1..=3 {
        entered(&format!("entry {start} while full"));
    }
    let read = || observed(layout, &root, clock);
    kill::report(&format!("while full: {}", line_or_panic_text(read)));
    std::fs::remove_file(&fill).expect("the fill file is removed");
    kill::report(&format!("freed: {}", line_or_panic_text(read)));
    support::append(layout, &["b"]);
    let again = self::opened(layout, clock, true);
    looped_reported("restart", layout, clock, again, &|| ());
    kill::report(&format!("restarted: {}", observed(layout, &root, clock)));
}

fn torn_child(layout: &Layout, clock: &StoreClock, opened: Opened, spec: &str) {
    let len = spec.parse::<usize>().expect("a payload's length");
    PAYLOAD_LEN.store(len, Ordering::SeqCst);
    let plan = Plan::of(Bend::Announced, Then::Exit);
    let _ = looped_over(layout, clock, opened, &plan, 4);
    panic!("the child's loop returned before its point");
}

const VOLUME_KIB: usize = 16 * 1024;
const NAMESPACE: &str = "a mount namespace of the case's own with a tmpfs";

fn namespaces() -> bool {
    let mut probe = Process::new("unshare");
    let probe = probe.args(["-Urm", "true"]).stdin(Stdio::null()).output();
    probe.is_ok_and(|ran| ran.status.success())
}

fn on_a_volume(case: &Case, len: usize, free: usize, offset: usize) -> Vec<String> {
    let vol = case.root().join(format!("vol-{len}-{free}-{offset}"));
    std::fs::create_dir(&vol).expect("the mount point is made");
    let script = format!(
        "mount -t tmpfs -o size={VOLUME_KIB}k,mode=700 tmpfs \"$1\" || exit 71; shift; exec \"$@\""
    );
    let exe = std::env::current_exe().expect("the test binary's path");
    let ran = Process::new("unshare")
        .args(["-Urm", "sh", "-c", &script, "sh"])
        .arg(&vol)
        .arg(exe)
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", format!("{FULL}{len} {free} {offset}"))
        .env("TOD_KILL_DIR", &vol)
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .stdin(Stdio::null())
        .output()
        .expect("the case runs in a mount namespace");
    let out = String::from_utf8_lossy(&ran.stdout);
    let err = String::from_utf8_lossy(&ran.stderr);
    assert!(
        ran.status.success(),
        "the child on the volume: {out}\n{err}"
    );
    let lines = out.lines().filter_map(|line| line.strip_prefix(TOKEN));
    lines.map(str::to_owned).collect()
}

#[test]
#[ignore = "a sweep for a table: TOD_FULL_SWEEP holds the payload's length, the sink's first length and \
            the first and last count of free pages; TOD_FULL_ARRIVALS holds the count of arrivals, 1 \
            where it is unset"]
fn a_sweep_of_free_pages_on_a_full_volume() {
    let spec = std::env::var("TOD_FULL_SWEEP").expect("TOD_FULL_SWEEP is set");
    let numbers = spec.split(' ').map(str::parse::<usize>);
    let numbers: Vec<usize> = numbers.map(|number| number.expect("a number")).collect();
    let [len, offset, first, last] = numbers[..] else {
        panic!("TOD_FULL_SWEEP names four numbers");
    };
    assert!(namespaces(), "{NAMESPACE}");
    let case = Case::new("serve-held-full-sweep");
    for free in first..=last {
        for line in on_a_volume(&case, len, free, offset) {
            eprintln!("held: full: payload {len}, first length {offset}, free {free}: {line}");
        }
    }
    case.finish();
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    Nothing,
    Partial(usize),
    Whole,
}

#[derive(Debug, Clone, Copy)]
enum Aim {
    Growth,
    Behind(u64),
}

fn first_line_to(case: &Case, offset: usize) {
    if offset > 0 {
        let empty = sink_line(ZEROS, "", ZEROS, 1).len();
        let fill = "0".repeat(offset - empty);
        append_to_sink(case, sink_line(ZEROS, &fill, ZEROS, 1).as_bytes());
    }
}

fn killed_inside_the_append(case: &Case, len: usize, aim: Aim) -> Left {
    let sink = case.layout().data().join(SINK);
    let length = || std::fs::metadata(&sink).expect("the sink reads").len();
    let base = length();
    let exe = std::env::current_exe().expect("the test binary's path");
    let role = format!("{TORN}{len}");
    let mut command = Process::new(exe);
    command
        .args([TEST, "--exact", "--nocapture", "--test-threads=1"])
        .env("TOD_KILL_ROLE", &role)
        .env("TOD_KILL_DIR", case.root())
        .env("TOD_KILL_PARENT", std::process::id().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = support::Child::start(command, &role);
    let report = format!("{TOKEN}{AT_DELIVER}");
    assert_eq!(child.line(support::OUT, TOKEN), report);
    let start = Instant::now();
    match aim {
        Aim::Growth => {
            while length() == base {
                assert!(start.elapsed() < support::DEADLINE, "the sink grows");
                std::hint::spin_loop();
            }
        }
        Aim::Behind(micros) => {
            while start.elapsed() < Duration::from_micros(micros) {
                std::hint::spin_loop();
            }
        }
    }
    assert!(child.signal(9), "the signal is sent");
    let ran = child.kill();
    assert_eq!(ran.status.signal(), Some(9), "SIGKILL ended the child");
    let bytes = std::fs::read(&sink).expect("the sink reads");
    let (now, _, partial) = length_lines_and_partial(&bytes);
    match (now as u64 == base, partial) {
        (true, _) => Left::Nothing,
        (false, 0) => Left::Whole,
        (false, partial) => Left::Partial(partial),
    }
}

#[test]
#[ignore = "a count for a table: TOD_TORN_SWEEP holds the payload's length, the sink's first length, the \
            count of kills and the least and the greatest delay in microseconds, both 0 for a kill at the \
            file's growth"]
fn a_count_of_kills_inside_the_sinks_append() {
    let spec = std::env::var("TOD_TORN_SWEEP").expect("TOD_TORN_SWEEP is set");
    let numbers = spec.split(' ').map(str::parse::<usize>);
    let numbers: Vec<usize> = numbers.map(|number| number.expect("a number")).collect();
    let [len, offset, kills, least, most] = numbers[..] else {
        panic!("TOD_TORN_SWEEP names five numbers");
    };
    let mut draws = kill::Draws::new(kill::seed());
    let (mut nothing, mut whole, mut partials) = (0, 0, Vec::new());
    for _ in 0..kills {
        let (case, _) = publishing("serve-held-torn-count", &["a"]);
        first_line_to(&case, offset);
        let aim = match most {
            0 => Aim::Growth,
            most => Aim::Behind(draws.within(least as u64, most as u64)),
        };
        match killed_inside_the_append(&case, len, aim) {
            Left::Nothing => nothing += 1,
            Left::Whole => whole += 1,
            Left::Partial(partial) => partials.push(partial),
        }
        case.finish();
    }
    eprintln!(
        "held: torn: payload {len}, first length {offset}, {kills} kills, delay {least} to {most}: no \
         byte {nothing}, partial {}, whole {whole}; partial lengths {partials:?}",
        partials.len()
    );
}

const TORN_PAYLOAD: usize = 262_144;
const TORN_FIRST: usize = 238;
const TORN_KILLS: usize = 16;
const UNAVAILABLE: &str = "Unavailable (the destination file ends in a partial line)";
const KEY_OPENS: usize = "{\"key\":\"".len();

#[test]
fn a_kill_inside_the_sinks_append_leaves_a_partial_line_that_holds_two_tasks_at_the_restart_bound()
{
    let mut left = Vec::new();
    let torn = (0..TORN_KILLS).find_map(|_| {
        let (case, clock) = publishing("serve-held-torn", &["a"]);
        first_line_to(&case, TORN_FIRST);
        left.push(killed_inside_the_append(&case, TORN_PAYLOAD, Aim::Growth));
        match left.last() {
            Some(Left::Partial(partial)) => Some((case, clock, *partial)),
            _ => {
                case.finish();
                None
            }
        }
    });
    let (case, clock, partial) = torn.unwrap_or_else(|| panic!("no partial line: {left:?}"));
    let layout = case.layout();
    let held = Held::read(&case, &clock);
    let operation = one(&held);
    let open = (OperationState::Dispatched, None, false);
    assert_eq!(held.stands(operation), open, "behind the kill");
    let whole = TORN_FIRST + sink_line(ZEROS, "", ZEROS, 2).len() + 2 * TORN_PAYLOAD;
    assert_eq!(held.sink.len(), TORN_FIRST + partial);
    assert_eq!(
        held.sink.len() % PAGE_BYTES,
        0,
        "the append stops at a page's end"
    );
    assert!(held.sink[TORN_FIRST..].starts_with(key_prefix(operation).as_bytes()));
    let sink = FileDestination::open(&layout.data().join(SINK)).expect("the sink opens");
    assert_eq!(looked(&sink, &held.operations[0]), UNAVAILABLE);
    let lines = status(&case, &clock);
    let health = support::status(&layout).0;
    eprintln!(
        "held: torn: a kill at the first growth of the sink's file leaves {partial} bytes of a line of \
         {} ({left:?}); the operation Dispatched, lookup {UNAVAILABLE}; the task Running with {} \
         grants; status alerts: restarts {}; the health file of the ended process reads {health}",
        whole - TORN_FIRST,
        held.tasks[0].grants_since_step,
        alerts(&lines, "restarts")
    );
    assert_eq!(
        (alerts(&lines, "restarts"), health.as_str()),
        (0, "healthy")
    );
    support::append(&layout, &["b"]);
    let (steps, said) = looped(&case, &clock, &Plan::straight(), FULL_ROUNDS);
    let (count, held) = (passes(&steps), Held::read(&case, &clock));
    let stood: Vec<_> = held
        .tasks
        .iter()
        .map(|task| (task.state, task.grants_since_step))
        .collect();
    let states: Vec<_> = held.operations.iter().map(|row| row.state).collect();
    let looks: Vec<_> = held
        .operations
        .iter()
        .map(|row| looked(&sink, row))
        .collect();
    let refusals = said.iter().filter(|said| matches!(said, Said::Refused(_)));
    let (lines, refusals) = (status(&case, &clock), refusals.count());
    let health = support::status(&layout).0;
    eprintln!(
        "held: torn: a new start with a second arrival, {FULL_ROUNDS} lease terms: claimed {}, started \
         {}, not started {}, ended with no step {}; refusals answered to runs: {refusals}; the tasks \
         {stood:?}; the operations {states:?}, lookup {looks:?}; status alerts: restarts {}; the \
         health file reads {health}; the sink holds {} bytes and {} lines",
        count.claimed,
        count.started,
        count.not_started,
        count.gone,
        alerts(&lines, "restarts"),
        held.sink.len(),
        held.lines()
    );
    let bound = RESTART_BOUND as usize;
    assert_eq!((count.claimed, count.started), (2 * bound - 1, bound));
    assert_eq!((count.not_started, refusals), (bound - 1, bound));
    assert_eq!(stood, [(TaskState::Running, RESTART_BOUND); 2]);
    assert_eq!(states, [OperationState::Dispatched; 2]);
    assert!(looks.iter().any(|look| look == UNAVAILABLE), "{looks:?}");
    assert_eq!(
        (alerts(&lines, "restarts"), health.as_str()),
        (2, "healthy")
    );
    assert_eq!(held.sink.len(), TORN_FIRST + partial, "no later byte");
    case.finish();
}

fn the_line<'a>(lines: &'a [String], name: &str) -> &'a str {
    let line = lines.iter().find(|line| line.starts_with(name));
    line.unwrap_or_else(|| panic!("no line of {name} in {lines:?}"))
}

fn holds(line: &str, parts: &[&str]) {
    for part in parts {
        assert!(line.contains(part), "{part} stands in the line: {line}");
    }
}

fn ends_partial_and_checked(lines: &[String], inside_key: bool) -> bool {
    let behind = the_line(lines, "behind the loop");
    let restarted = the_line(lines, "restarted");
    if behind.contains("partial 0;") {
        let done = "task Done with 0 grants; task Done with 0 grants";
        holds(restarted, &[done, " lines, partial 0", "health healthy"]);
        return false;
    }
    let full = "faults: records Some(Fault { phase: Commit, class: Full, code: 13 })";
    holds(
        the_line(lines, "full:"),
        &["loop status 1", "claimed 1, started 1", full],
    );
    let up = "\"status\":\"healthy\"";
    holds(behind, &[up, "health.json.new: Some(0)"]);
    holds(
        the_line(lines, "a start with no free page"),
        &["status 1", up],
    );
    let down = "\"status\":\"unhealthy\",\"reason\":\"stores\"";
    for start in 1..=3 {
        let entry = the_line(lines, &format!("entry {start} while full"));
        holds(entry, &["status 1", down]);
    }
    let open = format!("operation Dispatched, receipt None, lookup {UNAVAILABLE}");
    let one = "task Running with 1 grants";
    holds(
        the_line(lines, "while full"),
        &[&open, one, "status alerts []"],
    );
    holds(the_line(lines, "freed"), &[&open, one, "status alerts []"]);
    let (wakes, refused) = match inside_key {
        true => ("claimed 15, started 1, not started 14", 2),
        false => ("claimed 15, started 8, not started 7", 1),
    };
    holds(the_line(lines, "restart:"), &["loop status 0", wakes]);
    let both = "task Running with 8 grants; task Running with 8 grants";
    holds(restarted, &[&open, both, "health healthy"]);
    assert_eq!(
        restarted.matches(UNAVAILABLE).count(),
        refused,
        "{restarted}"
    );
    assert_eq!(
        restarted.matches("alert kind=restarts").count(),
        2,
        "{restarted}"
    );
    assert_eq!(
        restarted.matches("operation Dispatched").count(),
        2,
        "{restarted}"
    );
    true
}

#[test]
fn a_full_volume_inside_the_sinks_line_ends_the_service_and_leaves_a_partial_line() {
    if !namespaces() {
        return support::waived("held-full-volume", NAMESPACE);
    }
    let case = Case::new("serve-held-full");
    let pages = |first: usize, last: usize, step: usize| (first..=last).step_by(step);
    let sweeps = [
        (12, PAGE_BYTES - FITS, pages(24, 38, 1)),
        (12, PAGE_BYTES - KEY_OPENS, pages(24, 38, 1)),
        (2_048, 0, pages(26, 40, 1)),
        (65_536, 0, pages(44, 86, 6)),
    ];
    for (len, first, frees) in sweeps {
        let inside_key = first == PAGE_BYTES - KEY_OPENS;
        let (mut rows, mut torn) = (0, Vec::new());
        for free in frees {
            rows += 1;
            if ends_partial_and_checked(&on_a_volume(&case, len, free, first), inside_key) {
                torn.push(free);
            }
        }
        eprintln!(
            "held: full: a payload of {len} bytes behind a sink of {first} bytes, {rows} counts of \
             free pages: the sink ends partial at {torn:?}"
        );
        assert!(
            !torn.is_empty(),
            "a count of free pages leaves a partial line"
        );
    }
    case.finish();
}

fn made_operation(salt: u128) -> Operation {
    let at = Timestamp::from_millis(START);
    let scope = ScopeId::mint(at, 1).expect("a scope's id");
    let compartment = CompartmentId::of(scope);
    let task = TaskId::mint(at, salt).expect("a task's id");
    let kind = EffectKind::new("comment").expect("an effect's kind");
    let id = OperationId::derive(compartment, task, Serves::Goal, &kind, &destination());
    let hash = tod_core::records::ContentHash::of(PAYLOAD);
    Operation::new(id, task, hash, destination(), scope, compartment, at)
}

fn line_of(operation: &Operation, ordinal: usize) -> String {
    let key = hex(operation.id.as_bytes());
    let hash = hex(operation.payload_hash.as_bytes());
    sink_line(&key, &hex(PAYLOAD), &hash, ordinal)
}

const LOOKUPS: usize = 64;

#[test]
fn a_partial_line_refuses_the_lookup_of_each_key_it_can_open_on_every_call() {
    let case = Case::new("serve-held-lengths");
    let path = case.root().join(SINK);
    let (held, torn) = (made_operation(2), made_operation(3));
    let first_digit = |row: &Operation| hex(row.id.as_bytes()).as_bytes()[0];
    let others = (4..).map(made_operation);
    let other = others
        .take(64)
        .find(|row| first_digit(row) != first_digit(&torn));
    let other = other.expect("a key with another first digit");
    let (whole, line) = (line_of(&held, 1), line_of(&torn, 2));
    for cut in [
        1,
        KEY_OPENS,
        KEY_OPENS + 1,
        40,
        72,
        73,
        74,
        100,
        line.len() - 1,
    ] {
        let bytes = [whole.as_bytes(), &line.as_bytes()[..cut]].concat();
        std::fs::write(&path, &bytes).expect("the file is written");
        let sink = FileDestination::open(&path).expect("the file opens");
        let rows = [&held, &torn, &other];
        let looks = |sink: &FileDestination| rows.map(|row| looked(sink, row));
        let once = looks(&sink);
        for _ in 0..LOOKUPS {
            assert_eq!(looks(&sink), once, "a later lookup answers as the first");
        }
        let sends = rows.map(|row| match sink.deliver(row, PAYLOAD) {
            Ok(receipt) => receipt.as_str().to_owned(),
            Err(error) => format!("{:?}", error.kind()),
        });
        drop(sink);
        let successor = FileDestination::open(&path).expect("the file opens again");
        assert_eq!(looks(&successor), once, "a new handle answers as the first");
        let left = std::fs::read(&path).expect("the file reads");
        assert_eq!(left, bytes, "no call changes the file");
        eprintln!(
            "held: lengths: a partial line of {cut} bytes: lookup of a held key, of the line's key and \
             of a third key {once:?}; deliver {sends:?}"
        );
        let third = if cut <= KEY_OPENS {
            UNAVAILABLE
        } else {
            "None"
        };
        assert_eq!(once, ["Some(line-1)", UNAVAILABLE, third]);
        assert_eq!(sends, ["line-1", "Unavailable", "Unavailable"]);
    }
    case.finish();
}
