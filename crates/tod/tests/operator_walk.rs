#![cfg(all(
    target_os = "linux",
    feature = "intake-spool",
    feature = "host-os",
    feature = "destination-file",
    feature = "listener-https"
))]

#[path = "service/support.rs"]
mod support;

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tod::serve::Host;
use tod::serve::health::{Reason, Status};
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Faults, IDLE, LIMITS, Stepped, Stepper, Wait, Woke};
use tod::serve::setup::STALE_AFTER_MS;
use tod::serve::wire::{self, Fixed};
use tod::stores;
use tod_core::ports::runner::{InMemoryRunner, PeerMove, ScriptedPeer};
use tod_core::records::{
    CancelRule, CorrelationId, Event, EventStatus, PENDING_AFTER_MS, Task, TaskState, Timestamp,
    Trigger, WorkerId,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{LEASE_TERM_MS, RESTART_BOUND, Step, StepEnd, WaitRequest};
use tod_host_os::{OsClock, OsEntropy};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{EndCause, Kernel, KernelError, PassKind, Worker};

use support::{Case, Log};

const TOD: &str = env!("CARGO_BIN_EXE_tod");

const DATA: &str = "<data>";

const ROOT: &str = "<root>";

struct Said {
    status: i32,
    out: String,
    err: String,
}

impl Said {
    fn lines(&self) -> Vec<&str> {
        self.out.lines().collect()
    }

    fn line(&self, opening: &str) -> &str {
        let found = self.out.lines().find(|line| line.starts_with(opening));
        found.unwrap_or_else(|| panic!("no line of {opening}: {:?}", self.out))
    }
}

fn field<'a>(line: &'a str, name: &str) -> &'a str {
    let opening = format!("{name}=");
    let found = line.split(' ').find_map(|part| part.strip_prefix(&opening));
    found.unwrap_or_else(|| panic!("no field {name}: {line}"))
}

fn say(data: &Path, words: &[&str]) -> Said {
    said(data, DATA, words)
}

fn said(place: &Path, mark: &str, words: &[&str]) -> Said {
    let shown = place.to_str().expect("a UTF-8 case path");
    let args = words.iter().map(|word| word.replace(mark, shown));
    let output = Command::new(TOD).args(args).output();
    let output = output.expect("the built binary runs");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8 output");
    let said = Said {
        status: output.status.code().expect("an exit status"),
        out: text(output.stdout),
        err: text(output.stderr),
    };
    println!("$ tod {}", words.join(" "));
    println!("status={}", said.status);
    for line in said.out.lines() {
        println!("stdout: {line}");
    }
    for line in said.err.lines() {
        println!("stderr: {}", line.replace(shown, mark));
    }
    said
}

fn note(text: &str) {
    println!("# {text}");
}

const HELD: &str = "the service holds the root";

fn held(data: &Path, words: &[&str]) {
    let said = say(data, words);
    let line = format!("tod {}: {HELD}\n", words[0]);
    assert_eq!(
        (said.status, said.out.as_str(), said.err.as_str()),
        (3, "", line.as_str()),
        "a word beside the live service"
    );
}

fn health(layout: &Layout) -> (String, String) {
    let text = fs::read_to_string(layout.health()).expect("the health file reads");
    println!("health.json: {}", text.trim_end());
    let (status, reason) = support::status(layout);
    (status, reason.as_str().unwrap_or("null").to_owned())
}

fn rows(data: &Path) -> (Vec<Event>, Vec<Task>) {
    let opened = stores::open_on(data, tod::load::host_clock()).expect("the stores open");
    let found = (
        support::events(&opened.records),
        support::tasks(&opened.records),
    );
    for event in &found.0 {
        let task = event
            .task
            .map_or_else(|| "-".to_owned(), |id| id.to_string());
        println!("row: event status={:?} task={task}", event.status);
    }
    for task in &found.1 {
        println!(
            "row: task id={} state={:?} grants_since_step={}",
            task.id, task.state, task.grants_since_step
        );
    }
    found
}

struct Service {
    idle: Receiver<()>,
    wake: Sender<Woke>,
    ended: JoinHandle<u8>,
    log: Log,
    shown: usize,
}

impl Service {
    fn start(root: &Path) -> Self {
        let (root, tls) = (root.to_path_buf(), support::tls());
        note("the entry starts over <root> with the line of the cases' support");
        Self::over(move |host| tod::serve::entry(support::line(), &root, host, tls))
    }

    fn with_peer(root: &Path, runner: Arc<InMemoryRunner>) -> Self {
        let (root, tls) = (root.to_path_buf(), support::tls());
        note("the service's loop starts over <root> with a runner of the case");
        Self::over(move |host| {
            let args = tod::serve::args::parse(support::line()).expect("the deployment's line");
            let wired = wire::wire(&args, &root, &host.store_clock, &host.stops, tls, host.fns);
            let wired = wired.expect("the root wires");
            let (faults, mut health) = (Faults::of(&wired.opened), wired.health);
            let ports =
                wire::service_ports(&wired.opened, &wired.fixed, wired.clock, wired.entropy);
            let stepper = Stepper::new(ports, runner).expect("a stepper over the runner");
            let gate = Status::Unhealthy(Reason::Gate);
            health.write(gate).expect("the settled line is written");
            tod::serve::run::run(stepper, &faults, host.wait, &host.stops, &mut health)
        })
    }

    fn over(serve: impl FnOnce(Host) -> u8 + Send + 'static) -> Self {
        let (waiting, idle) = mpsc::channel();
        let (wake, woken) = mpsc::channel();
        let log = Log::default();
        let wait: Wait = Box::new(move |_| {
            let _ = waiting.send(());
            woken.recv().unwrap_or(Woke::Done)
        });
        let (wait, stops) = support::guarded(wait, log.stops());
        let host = Host {
            store_clock: tod::load::host_clock(),
            wait,
            stops,
            fns: tod::serve::host::HostFns::system(),
        };
        let mut service = Self {
            idle,
            wake,
            ended: std::thread::spawn(move || serve(host)),
            log,
            shown: 0,
        };
        service.waits();
        service
    }

    fn waits(&mut self) -> Vec<Stepped> {
        let waited = self.idle.recv_timeout(support::DEADLINE);
        waited.expect("the loop reaches a wait");
        let steps = self.log.steps().split_off(self.shown);
        self.shown += steps.len();
        for step in &steps {
            println!("step: {step:?}");
        }
        println!("wait: the loop waits");
        steps
    }

    fn wake(&mut self) -> Vec<Stepped> {
        note("the wait answers again");
        self.wake.send(Woke::Again).expect("the loop waits");
        self.waits()
    }

    fn steps(&self) -> Vec<Stepped> {
        self.log.steps()
    }

    fn stop(self) -> u8 {
        note("the wait answers done");
        self.wake.send(Woke::Done).expect("the loop waits");
        let status = self.ended.join().expect("the entry returns");
        println!("entry: status={status}");
        status
    }
}

fn ended(steps: &[Stepped], cause: EndCause) -> usize {
    let ends = steps
        .iter()
        .filter(|step| matches!(step, Stepped::Passed(pass) if pass.did == PassKind::Ended(cause)));
    ends.count()
}

fn mode(path: &Path) -> u32 {
    let found = fs::symlink_metadata(path).expect("the entry reads");
    found.permissions().mode() & 0o7777
}

fn tree(dir: &Path, root: &Path) {
    let entries = fs::read_dir(dir).expect("a listing");
    let mut paths: Vec<PathBuf> = entries
        .map(|entry| entry.expect("an entry").path())
        .collect();
    paths.sort();
    for path in paths {
        let kind = if path.is_dir() { "d" } else { "-" };
        let shown = path.strip_prefix(root).expect("a path under the root");
        println!("tree: {kind} {:04o} {}", mode(&path), shown.display());
        if path.is_dir() {
            tree(&path, root);
        }
    }
}

#[test]
fn a_root_of_the_two_stores_alone_takes_the_four_words() {
    let case = Case::new("walk-bare");
    let root = case.root().join("root");
    note("stores::create makes the root");
    drop(stores::create(&root).expect("a new root"));
    tree(case.root(), case.root());

    let empty = say(&root, &["status", DATA]);
    assert_eq!((empty.status, empty.lines().len()), (0, 1));
    assert_eq!(field(empty.line("status "), "paused"), "no");
    assert_eq!(field(empty.line("status "), "sources"), "0");
    let lifted = say(&root, &["resume", DATA]);
    assert_eq!(
        lifted.status, 0,
        "a resume of a store that never was paused"
    );

    let first = say(&root, &["pause", DATA]);
    assert_eq!(first.status, 0);
    let first = field(first.line("status "), "paused_at_ms").to_owned();
    let shown = say(&root, &["status", DATA]);
    assert_eq!((shown.status, shown.lines().len()), (0, 2));
    assert_eq!(field(shown.line("alert "), "onset_ms"), first);
    assert_eq!(field(shown.line("alert "), "recorded"), "yes");
    assert_eq!(say(&root, &["resume", DATA]).status, 0);

    note("a second pause behind the resume");
    let second = say(&root, &["pause", DATA]);
    assert_eq!(second.status, 0);
    let second = field(second.line("status "), "paused_at_ms").to_owned();
    assert_ne!(first, second);
    let shown = say(&root, &["status", DATA]);
    assert_eq!((shown.status, shown.lines().len()), (0, 2));
    assert_eq!(field(shown.line("alert "), "onset_ms"), second);
    assert_eq!(field(shown.line("alert "), "recorded"), "yes");
    assert_eq!(say(&root, &["resume", DATA]).status, 0);
    let clear = say(&root, &["status", DATA]);
    assert_eq!((clear.status, clear.lines().len()), (0, 1));

    let none = "0123456789abcdef0123456789abcdef";
    assert_eq!(say(&root, &["cancel", DATA, none]).status, 1);

    note("a pause whose standard output is the full device");
    let full = fs::OpenOptions::new().write(true).open("/dev/full");
    let mut pause = Command::new(TOD);
    pause.arg("pause").arg(&root);
    pause.stdout(full.expect("the full device opens"));
    let refused = pause.output().expect("the built binary runs");
    let line = String::from_utf8_lossy(&refused.stderr).into_owned();
    println!("$ tod pause <data> > /dev/full");
    println!("status={:?}", refused.status.code());
    println!("stderr: {}", line.trim_end());
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(line, "tod pause: standard output failed\n");
    let stands = say(&root, &["status", DATA]);
    assert_eq!(field(stands.line("status "), "paused"), "yes");
    case.finish();
}

#[test]
fn one_arrival_ends_as_one_event_handled_and_one_task_done() {
    let case = Case::new("walk-path");
    let layout = case.layout();
    let data = layout.data().to_path_buf();

    note("no root stands yet");
    let absent = say(&data, &["status", DATA]);
    assert_eq!((absent.status, absent.lines().len()), (1, 0));
    assert_eq!(absent.err, "tod status: the stores did not open\n");

    let mut service = Service::start(case.root());
    assert_eq!(health(&layout), ("unhealthy".to_owned(), "gate".to_owned()));

    note("the operator's root is var/tod/data of the service's root");
    let outer = said(case.root(), ROOT, &["status", ROOT]);
    assert_eq!(outer.status, 1, "the service's own root holds no stores");
    assert_eq!(outer.err, "tod status: the stores did not open\n");
    note("beside the service the word ends at status 3; the stopped root takes it");
    held(&data, &["status", DATA]);
    assert_eq!(service.stop(), 0);
    let quiet = say(&data, &["status", DATA]);
    assert_eq!((quiet.status, quiet.lines().len()), (0, 2));
    assert_eq!(field(quiet.line("status "), "paused"), "no");
    assert_eq!(field(quiet.line("status "), "sources"), "1");
    let source = quiet.line("source=");
    assert_eq!(field(source, "source"), "intake");
    assert_eq!(field(source, "state"), "quiet");
    let first: u64 = field(source, "position").parse().expect("a position");
    assert_eq!(field(source, "pending"), "0");

    note("one arrival is appended to the spool through a handle of the case");
    service = Service::start(case.root());
    support::append(&layout, &["walk-1"]);
    let steps = service.wake();
    assert_eq!(ended(&steps, EndCause::Finished), 1, "{steps:?}");
    let (events, tasks) = rows(&data);
    assert_eq!((events.len(), tasks.len()), (1, 1));
    assert_eq!(events[0].status, EventStatus::Handled);
    assert_eq!(events[0].task, Some(tasks[0].id));
    assert_eq!(tasks[0].state, TaskState::Done);
    assert_eq!(tasks[0].grants_since_step, 0);
    let id = tasks[0].id.to_string();
    held(&data, &["cancel", DATA, &id]);
    assert_eq!(service.stop(), 0);
    let after = say(&data, &["status", DATA]);
    assert_eq!((after.status, after.lines().len()), (0, 2));
    let source = after.line("source=");
    assert_eq!(field(source, "state"), "quiet");
    assert_eq!(field(source, "position"), (first + 1).to_string());
    assert_eq!(field(source, "pending"), "0");

    note("cancel of the finished task, of an absent task and of a malformed id");
    let done = say(&data, &["cancel", DATA, &id]);
    assert_eq!((done.status, done.lines().len()), (1, 0));
    assert_eq!(done.err, format!("tod cancel: {id}: the task is done\n"));
    let none = "0123456789abcdef0123456789abcdef";
    let gone = say(&data, &["cancel", DATA, none]);
    assert_eq!((gone.status, gone.lines().len()), (1, 0));
    assert_eq!(
        gone.err,
        format!("tod cancel: {none}: no task stands at the id\n")
    );
    assert_eq!(say(&data, &["cancel", DATA, "ABCDEF"]).status, 2);

    note("behind the clean stop the health file keeps the stopped process's line");
    assert_eq!(health(&layout), ("unhealthy".to_owned(), "gate".to_owned()));
    tree(case.root(), case.root());
    assert_eq!(mode(layout.health()), 0o600);
    assert_eq!(mode(&data), 0o700);
    let pid = support::health(&layout)["pid"].as_u64();
    assert_eq!(pid, Some(u64::from(std::process::id())));
    let stopped = say(&data, &["status", DATA]);
    assert_eq!((stopped.status, stopped.lines().len()), (0, 2));
    case.finish();
}

#[test]
fn a_paused_store_is_shown_by_status_and_ended_by_resume() {
    let case = Case::new("walk-pause");
    let layout = case.layout();
    let data = layout.data().to_path_buf();
    let service = Service::start(case.root());
    note("beside the service each word ends at status 3; the pause is said on the stopped root");
    held(&data, &["pause", DATA]);
    held(&data, &["status", DATA]);
    held(&data, &["resume", DATA]);
    assert_eq!(service.stop(), 0);

    let paused = say(&data, &["pause", DATA]);
    assert_eq!((paused.status, paused.lines().len()), (0, 1));
    let header = paused.line("status ");
    assert_eq!(field(header, "paused"), "yes");
    assert_eq!(field(header, "sources"), "-");
    let at = field(header, "paused_at_ms").to_owned();
    let again = say(&data, &["pause", DATA]);
    assert_eq!(again.status, 0);
    assert_eq!(field(again.line("status "), "paused_at_ms"), at);

    let shown = say(&data, &["status", DATA]);
    assert_eq!((shown.status, shown.lines().len()), (0, 3));
    assert_eq!(field(shown.line("status "), "paused"), "yes");
    assert_eq!(field(shown.line("status "), "paused_at_ms"), at);
    assert_eq!(field(shown.line("source="), "state"), "paused");
    let alert = shown.line("alert ");
    assert_eq!(field(alert, "kind"), "pause");
    assert_eq!(field(alert, "subject"), "store");
    assert_eq!(field(alert, "onset_ms"), at);
    assert_eq!(field(alert, "recorded"), "yes");
    note("the health file holds no word of the pause");
    assert_eq!(health(&layout), ("unhealthy".to_owned(), "gate".to_owned()));

    note("the pause stands at the next start; one arrival under it");
    let mut service = Service::start(case.root());
    support::append(&layout, &["pause-1"]);
    let steps = service.wake();
    assert!(
        steps.iter().all(|step| matches!(step, Stepped::Paused(_))),
        "{steps:?}"
    );
    assert!(
        matches!(&steps[0], Stepped::Paused(took) if took.stored == 1 && took.bound == 0),
        "{steps:?}"
    );
    assert_eq!(health(&layout), ("unhealthy".to_owned(), "gate".to_owned()));
    assert_eq!(service.stop(), 0);
    let held = say(&data, &["status", DATA]);
    assert_eq!(held.status, 0);
    assert_eq!(field(held.line("source="), "state"), "paused");
    assert_eq!(field(held.line("source="), "pending"), "1");
    let (events, tasks) = rows(&data);
    assert_eq!((events.len(), tasks.len()), (1, 0));
    assert_eq!(
        (events[0].status, events[0].task),
        (EventStatus::Pending, None)
    );

    let resumed = say(&data, &["resume", DATA]);
    assert_eq!((resumed.status, resumed.lines().len()), (0, 1));
    assert_eq!(field(resumed.line("status "), "paused"), "no");
    assert_eq!(field(resumed.line("status "), "paused_at_ms"), "-");
    let twice = say(&data, &["resume", DATA]);
    assert_eq!(twice.status, 0);
    assert_eq!(field(twice.line("status "), "paused"), "no");

    note("the next start's first pass takes up the work");
    let service = Service::start(case.root());
    let steps = service.steps();
    assert_eq!(ended(&steps, EndCause::Finished), 1, "{steps:?}");
    assert_eq!(service.stop(), 0);
    let lifted = say(&data, &["status", DATA]);
    assert_eq!((lifted.status, lifted.lines().len()), (0, 2));
    assert_eq!(field(lifted.line("status "), "paused"), "no");
    assert_eq!(field(lifted.line("source="), "state"), "quiet");
    assert_eq!(field(lifted.line("source="), "pending"), "0");
    let (events, tasks) = rows(&data);
    assert_eq!((events.len(), tasks.len()), (1, 1));
    assert_eq!(events[0].status, EventStatus::Handled);
    assert_eq!(tasks[0].state, TaskState::Done);

    case.finish();
}

fn bound_by_eight_grants(case: &Case) -> String {
    let opened = tod::load::set_up(case.root(), &tod::load::host_clock()).ok();
    let opened = opened.expect("the standing root opens");
    let fixed = Fixed::default();
    let entropy = Arc::new(OsEntropy::system().expect("the random device opens"));
    let ports = wire::service_ports(&opened, &fixed, Arc::new(OsClock::system()), entropy);
    let sources = vec![support::source()];
    let worker = Worker::new(ports.clone(), fixed.runner.clone(), sources, LIMITS);
    let took = worker.expect("a worker of the case").take_in();
    println!("take-in: {took:?}");
    assert_eq!((took.stored, took.bound), (1, 1));
    let task = support::tasks(&*opened.records)[0].id;
    let holder = WorkerId::mint(Timestamp::from_millis(1), 1).expect("an id inside the range");
    let kernel = Kernel::new(ports, holder);
    for grant in 1..=RESTART_BOUND {
        let lease = kernel.claim(task).expect("a grant below the bound");
        println!("claim {grant}: granted with token {}", lease.token.get());
    }
    let ninth = kernel.claim(task);
    println!("claim {}: {ninth:?}", RESTART_BOUND + 1);
    assert_eq!(ninth, Err(KernelError::RestartBound));
    task.to_string()
}

fn restarts(said: &Said) -> Vec<&str> {
    let lines = said.out.lines();
    lines
        .filter(|line| line.starts_with("alert kind=restarts "))
        .collect()
}

#[test]
fn a_task_at_the_restart_bound_is_shown_behind_its_lease_and_ended_by_cancel() {
    let case = Case::new("walk-bound");
    let layout = case.layout();
    let data = layout.data().to_path_buf();
    assert_eq!(Service::start(case.root()).stop(), 0);

    note("no service runs; one arrival is appended, a worker of the case takes it in");
    note("and one holder claims the task with no step between the claims");
    support::append(&layout, &["bound-1"]);
    let id = bound_by_eight_grants(&case);

    note("while the last grant's lease is live, status lists no task");
    let live = say(&data, &["status", DATA]);
    assert_eq!((live.status, restarts(&live).len()), (0, 0));
    note("the case sleeps past the lease term");
    std::thread::sleep(Duration::from_millis(LEASE_TERM_MS + 1_500));
    let shown = say(&data, &["status", DATA]);
    assert_eq!(shown.status, 0);
    let alerts = restarts(&shown);
    assert_eq!(alerts.len(), 1, "{:?}", shown.out);
    assert_eq!(field(alerts[0], "subject"), id);
    assert_eq!(field(alerts[0], "recorded"), "yes");

    let service = Service::start(case.root());
    assert_eq!(health(&layout), ("unhealthy".to_owned(), "gate".to_owned()));
    let (events, tasks) = rows(&data);
    assert_eq!((events.len(), tasks.len()), (1, 1));
    assert_eq!(events[0].status, EventStatus::Pending);
    assert_eq!(tasks[0].grants_since_step, RESTART_BOUND);
    note(
        "beside the service the words end at status 3; the alert and the cancel need the stopped root",
    );
    held(&data, &["status", DATA]);
    held(&data, &["cancel", DATA, &id]);
    assert_eq!(service.stop(), 0);
    assert_eq!(restarts(&say(&data, &["status", DATA])).len(), 1);

    let line = format!("task id={id} state=cancelled\n");
    let cancelled = say(&data, &["cancel", DATA, &id]);
    assert_eq!(
        (cancelled.status, cancelled.out.as_str()),
        (0, line.as_str())
    );
    let twice = say(&data, &["cancel", DATA, &id]);
    assert_eq!((twice.status, twice.out.as_str()), (0, line.as_str()));

    let service = Service::start(case.root());
    println!("steps behind the cancel: {}", service.steps().len());
    assert_eq!(service.stop(), 0);
    let after = say(&data, &["status", DATA]);
    assert_eq!((after.status, restarts(&after).len()), (0, 0));
    assert_eq!(field(after.line("source="), "pending"), "0");
    let (events, tasks) = rows(&data);
    assert_eq!(events[0].status, EventStatus::Handled);
    assert_eq!(tasks[0].state, TaskState::Cancelled);

    case.finish();
}

fn entry(root: &Path, line: &[&str], tls: tod::serve::Tls) -> u8 {
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait: support::done_at_first_wait(),
        stops: support::no_stops(),
        fns: tod::serve::host::HostFns::system(),
    };
    let words: Vec<OsString> = support::words(line);
    let status = tod::serve::entry(words, root, host, tls);
    println!("entry: line {} status={status}", line.join(" "));
    status
}

fn settled(layout: &Layout) -> (String, String, u64) {
    let (status, reason) = health(layout);
    let pid = support::health(layout)["pid"].as_u64();
    (status, reason, pid.expect("a process id"))
}

fn alerts<'a>(said: &'a Said, kind: &str) -> Vec<&'a str> {
    let opening = format!("alert kind={kind} ");
    let lines = said.out.lines();
    lines.filter(|line| line.starts_with(&opening)).collect()
}

const CHILD: &str = "child";

const WAIT_MS: u64 = 2_000;

struct ParkingPeer {
    runs: Arc<AtomicUsize>,
    wait_ms: u64,
    waited: Arc<Mutex<Option<CorrelationId>>>,
}

impl ScriptedPeer for ParkingPeer {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let Some(reply) = reply else {
            return PeerMove::Ask(RunRequest::WakeContext);
        };
        let RunReply::WakeContext(context) = reply else {
            return PeerMove::Exit;
        };
        let step = if self.runs.fetch_add(1, Ordering::SeqCst) == 0 {
            let now = tod::load::host_clock()();
            let id = CorrelationId::mint(now, 1).expect("an id inside the range");
            *self.waited.lock().expect("the wait's id") = Some(id);
            let deadline = Timestamp::from_millis(now.as_millis() + self.wait_ms);
            let wait =
                WaitRequest::new(id, Trigger::CompletionEvent, deadline, CancelRule::WithTask);
            let handled = context.pending_events.clone();
            Step::new(handled, vec![wait], Vec::new(), StepEnd::Park)
        } else {
            let handled = context.pending_events.clone();
            Step::new(handled, Vec::new(), Vec::new(), StepEnd::Finish)
        };
        PeerMove::Ask(RunRequest::CommitStep(step))
    }
}

struct Parked {
    service: Service,
    runner: Arc<InMemoryRunner>,
    runs: Arc<AtomicUsize>,
    at: Instant,
    waited: CorrelationId,
}

fn parked(case: &Case, wait_ms: u64) -> Parked {
    let (layout, data) = (case.layout(), case.layout().data().to_path_buf());
    let (runner, runs) = (InMemoryRunner::default(), Arc::new(AtomicUsize::new(0)));
    let waited = Arc::new(Mutex::new(None));
    let (counted, named) = (Arc::clone(&runs), Arc::clone(&waited));
    runner.on_submit(Box::new(move |_| {
        let (runs, waited) = (Arc::clone(&counted), Arc::clone(&named));
        Box::new(ParkingPeer {
            runs,
            wait_ms,
            waited,
        })
    }));
    let runner = Arc::new(runner);
    let mut service = Service::with_peer(case.root(), Arc::clone(&runner));

    note("one arrival; the peer of the case parks its task on one wait");
    support::append(&layout, &["wait-1"]);
    let steps = service.wake();
    let at = Instant::now();
    assert_eq!(ended(&steps, EndCause::Parked), 1, "{steps:?}");
    let (events, tasks) = rows(&data);
    assert_eq!((events.len(), tasks.len()), (1, 1));
    assert_eq!(events[0].status, EventStatus::Handled);
    assert_eq!(tasks[0].state, TaskState::Waiting);
    note("beside the service the word ends at status 3");
    held(&data, &["status", DATA]);
    let waited = waited.lock().expect("the wait's id").expect("a wait");
    Parked {
        service,
        runner,
        runs,
        at,
        waited,
    }
}

fn ran_again(service: &mut Service, at: Instant) -> Duration {
    let limit = Duration::from_millis(LEASE_TERM_MS + 10_000);
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let steps = service.wake();
        if ended(&steps, EndCause::Finished) == 1 {
            return at.elapsed();
        }
        assert!(at.elapsed() < limit, "no run within {limit:?} of the park");
    }
}

fn complete(layout: &Layout, id: CorrelationId) {
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's spool handle");
    let arrival = support::arrival("done-1").with_correlation_id(id);
    let appended = spool.append(&support::source(), &arrival);
    appended.expect("the append returns");
}

#[test]
fn a_task_that_waits_is_shown_by_no_word_and_finishes_behind_its_wait_s_deadline() {
    let case = Case::new("walk-wait");
    let data = case.layout().data().to_path_buf();
    let Parked {
        mut service, runs, ..
    } = parked(&case, WAIT_MS);

    note("the case sleeps past the wait's deadline");
    std::thread::sleep(Duration::from_millis(WAIT_MS + 500));
    let steps = service.wake();
    assert_eq!(ended(&steps, EndCause::Finished), 1, "{steps:?}");
    let (_, tasks) = rows(&data);
    assert_eq!(tasks[0].state, TaskState::Done);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    assert_eq!(service.stop(), 0);
    let done = say(&data, &["status", DATA]);
    assert_eq!((done.status, done.lines().len()), (0, 2));
    case.finish();
}

#[test]
fn a_task_that_waits_across_a_restart_runs_again_behind_the_stopped_worker_s_lease() {
    let case = Case::new("walk-wait-restart");
    let data = case.layout().data().to_path_buf();
    let Parked {
        service,
        runner,
        runs,
        at,
        ..
    } = parked(&case, WAIT_MS);

    note(
        "the service stops at the end of its wait; on the stopped root status lists no waiting task",
    );
    assert_eq!(service.stop(), 0);
    let waiting = say(&data, &["status", DATA]);
    assert_eq!((waiting.status, waiting.lines().len()), (0, 2));
    assert_eq!(field(waiting.line("source="), "state"), "quiet");
    assert_eq!(field(waiting.line("source="), "pending"), "0");
    let mut service = Service::with_peer(case.root(), runner);

    note(
        "the case sleeps past the wait's deadline; the new worker settles the wait and claims nothing",
    );
    std::thread::sleep(Duration::from_millis(WAIT_MS + 500));
    let steps = service.wake();
    assert_eq!(ended(&steps, EndCause::Finished), 0, "{steps:?}");
    let (_, tasks) = rows(&data);
    assert_eq!(tasks[0].state, TaskState::Pending);

    note("the wait answers again each second until the task has run again");
    let finished = ran_again(&mut service, at);
    println!(
        "restart: finished_behind_the_park_ms={}",
        finished.as_millis()
    );
    let term = Duration::from_millis(LEASE_TERM_MS);
    assert!(
        finished + Duration::from_secs(2) >= term,
        "the task ran again {finished:?} behind its park, ahead of the stopped worker's lease"
    );
    let (_, tasks) = rows(&data);
    assert_eq!(tasks[0].state, TaskState::Done);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
    assert_eq!(service.stop(), 0);
    case.finish();
}

const LONG_WAIT_MS: u64 = 120_000;

fn completed(data: &Path, runs: &AtomicUsize) {
    let (events, tasks) = rows(data);
    assert_eq!((events.len(), tasks.len()), (2, 1));
    assert!(
        events
            .iter()
            .all(|event| event.status == EventStatus::Handled),
        "{events:?}"
    );
    assert_eq!(tasks[0].state, TaskState::Done);
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[test]
fn a_completion_runs_the_task_that_waits_in_the_pass_that_takes_it_in() {
    let case = Case::new("walk-completion");
    let (layout, data) = (case.layout(), case.layout().data().to_path_buf());
    let Parked {
        mut service,
        runs,
        at,
        waited,
        ..
    } = parked(&case, LONG_WAIT_MS);

    note("an arrival with the wait's correlation id; the service that parked the task takes it in");
    complete(&layout, waited);
    let steps = service.wake();
    assert_eq!(ended(&steps, EndCause::Finished), 1, "{steps:?}");
    println!(
        "completion: finished_behind_the_park_ms={}",
        at.elapsed().as_millis()
    );
    completed(&data, &runs);
    assert_eq!(service.stop(), 0);
    case.finish();
}

#[test]
fn a_completion_behind_a_restart_runs_the_task_behind_the_stopped_worker_s_lease() {
    let case = Case::new("walk-completion-restart");
    let (layout, data) = (case.layout(), case.layout().data().to_path_buf());
    let Parked {
        service,
        runner,
        runs,
        at,
        waited,
    } = parked(&case, LONG_WAIT_MS);

    note("the service stops at the end of its wait and a service starts again");
    assert_eq!(service.stop(), 0);
    let mut service = Service::with_peer(case.root(), runner);

    note(
        "an arrival with the wait's correlation id; the new worker settles the wait and claims nothing",
    );
    complete(&layout, waited);
    let steps = service.wake();
    assert_eq!(ended(&steps, EndCause::Finished), 0, "{steps:?}");
    let (_, tasks) = rows(&data);
    assert_eq!(tasks[0].state, TaskState::Pending);

    note("the wait answers again each second until the task has run again");
    let finished = ran_again(&mut service, at);
    println!(
        "restart: completion finished_behind_the_park_ms={}",
        finished.as_millis()
    );
    let term = Duration::from_millis(LEASE_TERM_MS);
    assert!(
        finished + Duration::from_secs(2) >= term,
        "the task ran again {finished:?} behind its park, ahead of the stopped worker's lease"
    );
    completed(&data, &runs);
    assert_eq!(service.stop(), 0);
    case.finish();
}

const UP: &str = "up";

const SHARED: &str = "shared";

#[test]
fn child() {
    let Some((role, words)) = support::role() else {
        return;
    };
    let dir = std::env::current_dir().expect("the child's working directory");
    let (root, wait): (PathBuf, Wait) = match role.as_str() {
        UP => {
            let mut ended: Option<Arc<AtomicBool>> = None;
            let wait = Box::new(move |_| {
                let ended = ended.get_or_insert_with(|| {
                    let flag = Arc::new(AtomicBool::new(false));
                    let raised = Arc::clone(&flag);
                    std::thread::spawn(move || {
                        let mut rest = Vec::new();
                        let _ = std::io::stdin().read_to_end(&mut rest);
                        raised.store(true, Ordering::SeqCst);
                    });
                    flag
                });
                std::thread::sleep(Duration::from_millis(100));
                if ended.load(Ordering::SeqCst) {
                    Woke::Done
                } else {
                    Woke::Again
                }
            });
            (dir, wait)
        }
        _ => (dir.join(SHARED), support::done_at_first_wait()),
    };
    let tls = support::read_tls();
    let host = Host {
        store_clock: tod::load::host_clock(),
        wait,
        stops: support::no_stops(),
        fns: tod::serve::host::HostFns::system(),
    };
    let status = tod::serve::entry(words, &root, host, tls);
    std::process::exit(i32::from(status));
}

const SIGINT: i32 = 2;

const SIGKILL: i32 = 9;

fn ignored(signal: i32) -> bool {
    let status = fs::read_to_string("/proc/self/status").expect("the process's status reads");
    let line = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
    let mask = u64::from_str_radix(line.expect("the ignored set").trim(), 16);
    mask.expect("a mask") & (1 << (signal - 1)) != 0
}

fn ended_by(signal: i32, name: &str) {
    let case = Case::new(name);
    let layout = case.layout();
    let data = layout.data().to_path_buf();
    note("the entry starts in a process of its own");
    let keys = support::keys().text();
    let mut up = support::Up::start(CHILD, case.root(), &support::LINE, &keys);
    let address = up.address();
    let address = address.unwrap_or_else(|stopped| panic!("{}", stopped.why));
    println!("start line: {} {address}", tod::serve::STARTED);
    let pid = up.id();
    let line = ("unhealthy".to_owned(), "gate".to_owned(), u64::from(pid));
    assert_eq!(settled(&layout), line);
    held(&data, &["status", DATA]);

    note(&format!("signal {signal} goes to the service's process"));
    assert!(support::signal(pid, signal), "the signal is sent");
    if ignored(signal) {
        note("this process ignores the signal, and its child inherits that");
        std::thread::sleep(Duration::from_millis(500));
        assert!(up.running(), "the service runs on");
        assert_eq!(settled(&layout), line);
        let ran = up.finish();
        println!("child: {}", ran.status);
        assert_eq!(ran.status.code(), Some(0));
    } else {
        let ran = up.finish();
        println!("child: {}", ran.status);
        assert_eq!(ran.status.signal(), Some(signal));
    }
    assert!(!support::signal(pid, 0), "no process stands at the id");
    note("the health file names the process that ended");
    assert_eq!(settled(&layout), line);
    let after = say(&data, &["status", DATA]);
    assert_eq!((after.status, after.lines().len()), (0, 2));

    note(
        "one arrival is appended while no service runs, and the next start opens the root in place",
    );
    support::append(&layout, &["down-1"]);
    let service = Service::start(case.root());
    assert_eq!(settled(&layout).2, u64::from(std::process::id()));
    let (events, tasks) = rows(&data);
    assert_eq!((events.len(), tasks.len()), (1, 1));
    assert_eq!(events[0].status, EventStatus::Handled);
    assert_eq!(tasks[0].state, TaskState::Done);
    assert_eq!(service.stop(), 0);
    case.finish();
}

#[test]
fn the_stop_signal_ends_the_service_and_the_health_file_keeps_its_line() {
    ended_by(support::SIGTERM, "walk-term");
}

#[test]
fn the_interrupt_signal_ends_the_service_and_the_health_file_keeps_its_line() {
    ended_by(SIGINT, "walk-int");
}

#[test]
fn the_kill_signal_ends_the_service_and_the_health_file_keeps_its_line() {
    ended_by(SIGKILL, "walk-kill");
}

#[test]
fn a_second_start_over_a_live_root_leaves_the_health_line_of_the_live_service() {
    let case = Case::new("walk-second");
    let layout = case.layout();
    let data = layout.data().to_path_buf();
    note("a first service starts in a process of its own");
    let keys = support::keys().text();
    let mut up = support::Up::start(CHILD, case.root(), &support::LINE, &keys);
    let address = up.address();
    let address = address.unwrap_or_else(|stopped| panic!("{}", stopped.why));
    let first = (
        "unhealthy".to_owned(),
        "gate".to_owned(),
        u64::from(up.id()),
    );
    assert_eq!(settled(&layout), first);

    note("a second start over the same root names the first one's port");
    let port = address.port().to_string();
    let mut same = support::LINE;
    same[5] = &port;
    assert_eq!(entry(case.root(), &same, support::tls()), 1);
    let second = settled(&layout);
    assert_eq!(
        second, first,
        "the second start left the line of the first service"
    );

    note("the first service still takes an arrival to its finished task");
    assert!(up.running(), "the first service runs on");
    support::append(&layout, &["second-1"]);
    let end = Instant::now() + support::DEADLINE;
    loop {
        let opened = stores::open_on(&data, tod::load::host_clock()).expect("the stores open");
        let tasks = support::tasks(&opened.records);
        if tasks.iter().any(|task| task.state == TaskState::Done) {
            break;
        }
        assert!(Instant::now() < end, "the first service finished no task");
        std::thread::sleep(Duration::from_millis(100));
    }
    rows(&data);
    assert_eq!(settled(&layout), second, "the live service wrote no line");

    note("the first service ends at the end of its standard input");
    let ran = up.finish();
    println!("child: {}", ran.status);
    assert_eq!(ran.status.code(), Some(0));
    assert_eq!(settled(&layout), second);
    case.finish();
}

#[test]
fn a_start_over_a_var_that_a_group_can_write_ends_at_status_1_with_no_file_and_no_line() {
    let case = Case::new("walk-shared");
    let var = case.root().join(SHARED).join("var");
    fs::create_dir_all(&var).expect("the case makes var");
    fs::set_permissions(&var, fs::Permissions::from_mode(0o770)).expect("a mode");
    let ran = support::spawn(CHILD, SHARED, case.root(), &support::LINE);
    println!("child: {}", ran.status);
    let streams = [&ran.stdout, &ran.stderr].map(|bytes| String::from_utf8_lossy(bytes));
    let said = |text: &str| text.lines().any(|line| line.contains("serve"));
    println!("stdout names the service: {}", said(&streams[0]));
    println!("stderr: {:?}", streams[1]);
    assert_eq!(ran.status.code(), Some(1));
    assert!(!said(&streams[0]) && !said(&streams[1]), "{streams:?}");
    tree(case.root(), case.root());
    assert_eq!(fs::read_dir(&var).expect("a listing").count(), 0);
    case.finish();
}

#[test]
fn a_stopped_service_reads_stale_past_the_bound_and_a_new_start_ends_it() {
    let case = Case::new("walk-stale");
    let layout = case.layout();
    let data = layout.data().to_path_buf();
    assert_eq!(Service::start(case.root()).stop(), 0);
    let fresh = say(&data, &["status", DATA]);
    assert_eq!(field(fresh.line("source="), "state"), "quiet");

    note("no service runs; the case sleeps past the staleness bound of the source");
    std::thread::sleep(Duration::from_millis(STALE_AFTER_MS + 1_500));
    let stale = say(&data, &["status", DATA]);
    assert_eq!(stale.status, 0);
    assert_eq!(field(stale.line("source="), "state"), "stale");
    let first = alerts(&stale, "stale");
    assert_eq!(first.len(), 1, "{:?}", stale.out);
    assert_eq!(field(first[0], "subject"), "intake");
    let again = say(&data, &["status", DATA]);
    let second = alerts(&again, "stale");
    assert_eq!(second.len(), 1, "{:?}", again.out);
    assert_eq!(field(second[0], "recorded"), "yes");
    assert_eq!(field(second[0], "onset_ms"), field(first[0], "onset_ms"));
    note("the health file still holds the line of the stopped process");
    assert_eq!(health(&layout), ("unhealthy".to_owned(), "gate".to_owned()));

    let service = Service::start(case.root());
    held(&data, &["status", DATA]);
    assert_eq!(service.stop(), 0);
    let live = say(&data, &["status", DATA]);
    assert_eq!(live.status, 0);
    assert_eq!(field(live.line("source="), "state"), "quiet");
    assert_eq!(alerts(&live, "stale").len(), 0, "{:?}", live.out);
    case.finish();
}

#[test]
fn a_pause_longer_than_the_old_work_threshold_shows_the_pending_alert_until_resume() {
    let case = Case::new("walk-long-pause");
    let layout = case.layout();
    let data = layout.data().to_path_buf();
    assert_eq!(Service::start(case.root()).stop(), 0);
    assert_eq!(say(&data, &["pause", DATA]).status, 0);
    let mut service = Service::start(case.root());
    support::append(&layout, &["long-1"]);
    service.wake();

    note("the wait answers again each idle period until the arrival is older than the threshold");
    let periods = PENDING_AFTER_MS / u64::try_from(IDLE.as_millis()).expect("a period") + 1;
    for _ in 0..periods {
        std::thread::sleep(IDLE);
        service.wake();
    }
    held(&data, &["status", DATA]);
    assert_eq!(service.stop(), 0);
    let held = say(&data, &["status", DATA]);
    assert_eq!(held.status, 0);
    assert_eq!(field(held.line("source="), "state"), "paused");
    assert_eq!(field(held.line("source="), "pending"), "1");
    assert_eq!(alerts(&held, "pause").len(), 1, "{:?}", held.out);
    let old = alerts(&held, "pending");
    assert_eq!(old.len(), 1, "{:?}", held.out);
    assert_eq!(field(old[0], "subject"), "intake");
    assert_eq!(alerts(&held, "stale").len(), 0, "{:?}", held.out);
    let (events, tasks) = rows(&data);
    assert_eq!((events.len(), tasks.len()), (1, 0));

    assert_eq!(say(&data, &["resume", DATA]).status, 0);
    let service = Service::start(case.root());
    let steps = service.steps();
    assert_eq!(ended(&steps, EndCause::Finished), 1, "{steps:?}");
    assert_eq!(service.stop(), 0);
    let lifted = say(&data, &["status", DATA]);
    assert_eq!((lifted.status, lifted.lines().len()), (0, 2));
    assert_eq!(field(lifted.line("source="), "state"), "quiet");
    case.finish();
}

#[test]
fn a_start_that_ends_unhealthy_is_shown_by_the_health_file_and_ended_by_a_new_start() {
    let case = Case::new("walk-unhealthy");
    let layout = case.layout();
    let data = layout.data().to_path_buf();
    let this = u64::from(std::process::id());
    let listener = ("unhealthy".to_owned(), "listener".to_owned(), this);

    note("a start whose port another listener of the case holds");
    let held = TcpListener::bind("127.0.0.1:0").expect("a listener of the case");
    let port = held.local_addr().expect("its address").port().to_string();
    let mut busy = support::LINE;
    busy[5] = &port;
    assert_eq!(entry(case.root(), &busy, support::tls()), 1);
    assert_eq!(settled(&layout), listener);

    note("the same start in a process of its own, for its two streams");
    let ran = support::spawn(CHILD, UP, case.root(), &busy);
    let streams = [&ran.stdout, &ran.stderr].map(|bytes| String::from_utf8_lossy(bytes));
    println!("child: {} stderr: {:?}", ran.status, streams[1]);
    assert_eq!(ran.status.code(), Some(1));
    let named = |text: &str| text.lines().any(|line| line.contains("serve"));
    assert!(!named(&streams[0]) && !named(&streams[1]), "{streams:?}");
    assert_eq!(health(&layout).1, "listener");
    assert_eq!(entry(case.root(), &busy, support::tls()), 1);
    assert_eq!(settled(&layout), listener);

    note("status reads the stores that the start built and holds no word of the start");
    let status = say(&data, &["status", DATA]);
    assert_eq!((status.status, status.lines().len()), (0, 2));
    assert_eq!(field(status.line("source="), "state"), "quiet");

    note("a refused line leaves the file as it stands");
    assert_eq!(entry(case.root(), &["--mode", "shadow"], support::tls()), 2);
    assert_eq!(settled(&layout), listener);

    note("a start whose key the TLS library refuses");
    let refused = tod::serve::Tls {
        key_pem: "no key".to_owned(),
        chain_pem: support::tls().chain_pem,
    };
    assert_eq!(entry(case.root(), &support::LINE, refused), 1);
    assert_eq!(settled(&layout), listener);

    note("a new start on a free port settles on the gate and ends at its first wait");
    assert_eq!(entry(case.root(), &support::LINE, support::tls()), 0);
    let gate = ("unhealthy".to_owned(), "gate".to_owned(), this);
    assert_eq!(settled(&layout), gate);
    drop(held);
    case.finish();
}
