use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tod::serve::Stops;
use tod::serve::agent::OnLaunch;
use tod::serve::health::Status;
use tod::serve::layout::{Layout, SPOOL};
use tod::serve::run::{Board, GateCounts, Stepped, Stepper, hand_over};
use tod::serve::stop::Stop;
use tod::serve::wire::service_ports;
use tod_core::ports::compute::Compute;
use tod_core::ports::intake::Intake;
use tod_core::ports::record_store::{Record, RecordKind};
use tod_core::ports::runner::{PeerMove, ScriptedPeer};
use tod_core::ports::sandbox::{COMMAND_V1, Sandbox};
use tod_core::records::{
    CorrelationId, EventId, EventStatus, Position, SourceId, TaskState, Timestamp, WaitState,
};
use tod_core::run::{RunReply, RunRequest};
use tod_core::verbs::{LEASE_TERM_MS, SANDBOX_TERM_MS, Step, StepEnd, ToolRequest};
use tod_intake_spool::IntakeSpool;
use tod_kernel::{PassKind, RequestKind};

use crate::configured::{self, Client, Door, Phase};
use crate::peer::{self, GRACE, Part, run_id, task};
use crate::support::{self, Case, LINE, START, StoreClock};

const PART: &str = "replay::part";
pub const EMPTY: &[u8] = br#"{"v":1,"feed":"dst","id":"empty","body":null}"#;
const RESULT: &str = "not started: no command";
const KILLED: i32 = 3;

#[test]
fn part() {
    peer::play(|_, _| Part::script(Replays(Vec::new())));
}

struct Replays(Vec<EventId>);

impl ScriptedPeer for Replays {
    fn next(&mut self, reply: Option<&RunReply>) -> PeerMove {
        let end = match reply {
            None => return PeerMove::Ask(RunRequest::WakeContext),
            Some(RunReply::WakeContext(context)) if context.pending_events.is_empty() => {
                StepEnd::Finish
            }
            Some(RunReply::WakeContext(context)) => {
                self.0.clone_from(&context.pending_events);
                let input = [&[COMMAND_V1][..], b"b 7"].concat();
                return PeerMove::Ask(RunRequest::RunTool(ToolRequest::new(input)));
            }
            Some(RunReply::Correlation(_)) => StepEnd::Park,
            Some(_) => return PeerMove::Exit,
        };
        let events = std::mem::take(&mut self.0);
        let step = Step::new(events, Vec::new(), Vec::new(), end);
        PeerMove::Ask(RunRequest::CommitStep(step))
    }
}

fn on_launch() -> OnLaunch {
    Arc::new(|_| peer::launch(PART, "replays", 0, GRACE))
}

fn sandbox(layout: &Layout) -> PathBuf {
    layout.data().join("sandbox")
}

fn job(sandbox: &Path) -> Vec<String> {
    let jobs = support::listing(&sandbox.join("jobs"));
    let [(job, _)] = &jobs[..] else {
        panic!("one job: {jobs:?}");
    };
    let names = support::listing(&sandbox.join("jobs").join(job));
    names.into_iter().map(|(name, _)| name).collect()
}

fn instance(sandbox: &Path) -> Vec<String> {
    let names = support::listing(&sandbox.join("instances/1"));
    names.into_iter().map(|(name, _)| name).collect()
}

fn calls_the_tool(stepped: &Stepped) -> bool {
    let Stepped::Passed(pass) = stepped else {
        return false;
    };
    matches!(&pass.did, PassKind::Relayed(turn) if turn.request == RequestKind::RunTool)
}

fn watched(sandbox: PathBuf, away: bool, then: impl Fn(&Path) + Send + Sync + 'static) -> Stops {
    let (aside, passes) = (sandbox.with_file_name("aside"), Mutex::new(None));
    support::stops(move |stop| {
        let mut passes = passes.lock().expect("the count of passes");
        match (stop, &mut *passes) {
            (Stop::Stepped(stepped), None) if calls_the_tool(stepped) => {
                assert_eq!(job(&sandbox), ["job"], "recorded at the call");
                if away {
                    fs::rename(&sandbox, &aside).expect("the directory leaves");
                }
                *passes = Some(0);
            }
            (Stop::Stepped(_), Some(count)) => *count += 1,
            (Stop::Appended, Some(count)) => {
                assert_eq!(*count > 0, away, "{count} passes ahead of the result");
                assert_eq!(instance(&sandbox), ["record"], "by the store's time");
                assert_eq!(job(&sandbox), ["job", "result"]);
                then(&sandbox);
            }
            _ => {}
        }
    })
}

fn posts() -> Phase<'static> {
    Box::new(|door| door.accept(EMPTY))
}

type Slot = Arc<Mutex<Option<Client>>>;

fn finish(slot: &Slot) {
    let client = slot.lock().expect("the client's slot").take();
    client.expect("a client of the start").finish();
}

fn served(
    root: &Path,
    clock: &StoreClock,
    launch: OnLaunch,
    phases: Vec<Phase<'static>>,
    stops: Stops,
    slot: &Slot,
) -> i32 {
    let keys = support::keys();
    let client = Client::new(&keys);
    let program = client.program();
    *slot.lock().expect("the client's slot") = Some(client);
    let mut host = support::host(clock, configured::wait(&keys, phases), stops);
    host.on_launch = launch;
    let status = configured::entry(root, host, &program, configured::names());
    finish(slot);
    i32::from(status)
}

fn triage() -> SourceId {
    SourceId::new("triage").expect("a source")
}

fn appended(layout: &Layout) -> u64 {
    let spool = IntakeSpool::open(&layout.data().join(SPOOL)).expect("the case's handle");
    let last = spool.last(&triage()).expect("the last position");
    last.get() % (1 << 20)
}

fn assert_settled_once(case: &Case, clock: &StoreClock) {
    let records = support::open_records(&case.layout(), clock);
    let waits = support::rows(&records, RecordKind::Wait);
    let [Record::Wait(wait)] = &waits[..] else {
        panic!("one wait: {waits:?}");
    };
    assert_eq!(wait.state, WaitState::Completed);
    let mut events = support::events(&records);
    assert_eq!(events.len(), 2, "the delivery and the result: {events:?}");
    events.retain(|event| event.correlation_id == Some(wait.correlation_id));
    let [event] = &events[..] else {
        panic!("one event of the result: {events:?}");
    };
    assert_eq!(event.delivery_id.source(), &triage());
    assert_eq!(event.status, EventStatus::Handled);
    let tasks = support::tasks(&records);
    let states: Vec<_> = tasks.iter().map(|task| task.state).collect();
    assert_eq!(states, [TaskState::Done]);
    let jobs = sandbox(&case.layout()).join("jobs");
    let result = jobs.join(wait.correlation_id.to_string()).join("result");
    assert_eq!(fs::read_to_string(result).expect("the result"), RESULT);
    assert_eq!(job(&sandbox(&case.layout())), ["job", "result", "sent"]);
}

fn operate(door: &Door, command: &str) {
    let body = format!(r#"{{"v":1,"command":"{command}"}}"#);
    let answer = support::document(&door.post("/v1/operator", body.as_bytes()));
    assert_eq!(answer["exit"], 0, "{answer}");
}

#[test]
fn a_tool_call_s_result_settles_its_wait_at_the_next_pass_that_reaches_the_directory() {
    for away in [false, true] {
        let (case, clock) = (Case::new("start-replay"), StoreClock::at(START));
        let stops = watched(sandbox(&case.layout()), away, |_| {});
        let (dir, stepped) = (sandbox(&case.layout()), clock.clone());
        let handed = dir.clone();
        let then: Phase<'static> = Box::new(move |door| match away {
            true => {
                operate(door, "pause");
                fs::rename(dir.with_file_name("aside"), &dir).expect("the directory is back");
            }
            false => stepped.advance(SANDBOX_TERM_MS),
        });
        let paused: Phase<'static> = Box::new(move |door| {
            if away {
                assert_eq!(door.health()["paused"], true);
                assert_eq!(job(&handed), ["job", "result", "sent"], "under the pause");
                operate(door, "resume");
            }
        });
        let (phases, slot) = (vec![posts(), then, paused], Slot::default());
        let status = served(case.root(), &clock, on_launch(), phases, stops, &slot);
        assert_eq!(status, 0);
        let ended = instance(&sandbox(&case.layout())).contains(&"ended".to_owned());
        assert_eq!(
            ended, !away,
            "the instance's limit is one hour of store time"
        );
        assert_eq!(appended(&case.layout()), 2, "the delivery and the result");
        assert_settled_once(&case, &clock);
        case.finish();
    }
}

const STREAKS: &str =
    "replay::each_streak_of_failed_passes_leaves_one_line_from_the_first_pass_of_the_start_on";
const BACK: &str = "the directory is back\n";

fn unswept() -> ! {
    let root = std::env::current_dir().expect("the case's root");
    let dir = sandbox(&Layout::new(&root).expect("the case's layout"));
    let passes = Arc::new(Mutex::new(Vec::new()));
    let (gone, stepped) = (dir.clone(), Arc::clone(&passes));
    let leaves = |dir: &Path| {
        fs::rename(dir, dir.with_file_name("aside")).expect("the directory leaves");
    };
    let stops = support::stops(move |stop| match stop {
        Stop::Written(Status::Healthy) => leaves(&gone),
        Stop::Stepped(_) => stepped.lock().expect("the passes").push(gone.exists()),
        _ => {}
    });
    let phase = |pass| -> Phase<'static> {
        let dir = dir.clone();
        Box::new(move |_| match pass {
            3 => {
                fs::rename(dir.with_file_name("aside"), &dir).expect("the directory is back");
                eprint!("{BACK}");
            }
            4 => leaves(&dir),
            _ => {}
        })
    };
    let (clock, phases) = (StoreClock::at(START), (1..7).map(phase).collect());
    let slot = Slot::default();
    let status = served(&root, &clock, on_launch(), phases, stops, &slot);
    let passes = passes.lock().expect("the passes").clone();
    assert_eq!(passes, [false, false, false, true, false, false, false]);
    std::process::exit(status)
}

#[test]
fn each_streak_of_failed_passes_leaves_one_line_from_the_first_pass_of_the_start_on() {
    if support::role().is_some() {
        unswept();
    }
    let case = Case::new("start-unswept");
    let command = support::rerun(STREAKS, "unswept", case.root(), &[]);
    let ran = support::ran_with(command, "the service", "");
    assert_eq!(ran.status.code(), Some(0), "{ran:?}");
    let dir = sandbox(&case.layout());
    let error = std::io::Error::from_raw_os_error(libc::ENOENT);
    let found = format!("unavailable: list instances: {error}");
    let line = format!("tod serve: stores: {}: {found}\n", dir.display());
    let errors = String::from_utf8_lossy(&ran.stderr);
    assert_eq!(errors, [&line, BACK, &line].concat());
    case.finish();
}

const STOPPED: &str =
    "replay::a_result_appended_and_not_marked_is_appended_once_more_by_the_next_start_alone";

fn stopped(end: &str) -> ! {
    let root = std::env::current_dir().expect("the case's root");
    let layout = Layout::new(&root).expect("the case's layout");
    let (slot, killed) = (Slot::default(), end == "killed");
    let held = Arc::clone(&slot);
    let then = move |sandbox: &Path| {
        if killed {
            finish(&held);
            std::process::exit(KILLED);
        }
        fs::rename(sandbox, sandbox.with_file_name("aside")).expect("the directory leaves");
    };
    let stops = watched(sandbox(&layout), false, then);
    let status = served(
        &root,
        &StoreClock::at(START),
        on_launch(),
        vec![posts()],
        stops,
        &slot,
    );
    std::process::exit(status)
}

#[test]
fn a_result_appended_and_not_marked_is_appended_once_more_by_the_next_start_alone() {
    if let Some((end, _)) = support::role() {
        stopped(&end);
    }
    for (end, status) in [("killed", KILLED), ("unmarked", 1)] {
        let case = Case::new("start-unsent");
        let (layout, sandbox) = (case.layout(), sandbox(&case.layout()));
        let command = support::rerun(STOPPED, end, case.root(), &[]);
        let ran = support::ran_with(command, "the service", "");
        assert_eq!(ran.status.code(), Some(status), "{ran:?}");
        assert_eq!(appended(&layout), 2, "{end}: the delivery and the result");
        if end == "unmarked" {
            let named = format!("tod serve: stores: {}: unavailable: ", sandbox.display());
            let errors = String::from_utf8_lossy(&ran.stderr);
            assert!(errors.starts_with(&named), "{errors}");
            assert_eq!(support::status(&layout), support::unhealthy("stores"));
            fs::rename(sandbox.with_file_name("aside"), &sandbox).expect("the directory is back");
        }
        let later = StoreClock::at(START + LEASE_TERM_MS + 1);
        let next = served(
            case.root(),
            &later,
            configured::child("fixed"),
            vec![Box::new(|_| {})],
            support::no_stops(),
            &Slot::default(),
        );
        assert_eq!(next, 0, "{end}");
        assert_eq!(appended(&layout), 3, "{end}: the result once more");
        assert_settled_once(&case, &later);
        case.finish();
    }
}

fn mode(path: &Path, bits: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(bits)).expect("the mode is set");
}

#[test]
fn a_configured_start_makes_the_adapter_s_directory_private_and_refuses_one_it_cannot_hold() {
    // SAFETY: `umask` takes one integer and touches no memory of this process.
    unsafe { libc::umask(0o022) };
    configured::close_inherited();
    let case = Case::new("start-sandbox");
    let dir = sandbox(&case.layout());
    let wired = configured::wired(&case, configured::names(), on_launch());
    drop(wired.expect("a first start"));
    let made = fs::metadata(&dir).expect("the adapter's directory");
    assert_eq!(made.permissions().mode() & 0o777, 0o700);
    let user = made.uid();
    let refused = |found: &str| {
        let ran = support::spawn("root::child", "configured", case.root(), &LINE);
        assert_eq!(ran.status.code(), Some(1), "{found}: {ran:?}");
        let line = format!("tod serve: stores: {}: {found}\n", dir.display());
        assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
        let status = support::status(&case.layout());
        assert_eq!(status, support::unhealthy("stores"), "{found}");
    };
    mode(&dir, 0o750);
    refused(&format!(
        "a directory, mode 0750, user {user}: permission denied"
    ));
    mode(&dir, 0o700);
    mode(&dir.join("jobs"), 0o750);
    refused("unavailable: open the directory: jobs: no directory that this user alone reaches");
    case.finish();
}

#[test]
fn a_failed_append_shows_on_the_row_of_triage_and_leaves_the_result_for_the_next_pass() {
    configured::close_inherited();
    let case = Case::new("start-unappended");
    let wired = configured::wired(&case, configured::names(), on_launch());
    let wired = wired.expect("the configured root wires");
    let made = wired.agent.as_ref().expect("the site's values");
    let jobs = made.jobs.as_ref().expect("the adapter");
    let (now, own): (_, [CorrelationId; 2]) = (Timestamp::from_millis(START), [1, 2].map(run_id));
    let instance = jobs.provision(task(), Timestamp::from_millis(START + 1));
    let instance = instance.expect("an instance");
    for job in own {
        let submitted = jobs.submit(instance, job, &[COMMAND_V1]);
        submitted.expect("the job is recorded");
    }
    let (clock, entropy) = (wired.clock.clone(), wired.entropy.clone());
    let ports = service_ports(&wired.opened, &wired.fixed, clock, entropy);
    let policy = Some(made.policy.clone());
    let stepper = Stepper::under(ports, made.runner.clone(), policy).expect("a stepper");
    let (spool, refused) = (wired.opened.spool.clone(), Box::new(GateCounts::default));
    let board = Board::new(&stepper, &wired.health, spool, refused);
    let appends = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&appends);
    let stops = support::stops(move |stop| {
        if let Stop::Appended = stop {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    let passed = |landed: usize, kind: Value| {
        let streak = &mut (PathBuf::new(), false);
        let handed = hand_over(jobs, now, &wired.producer, &board.shown, &stops, streak);
        assert_eq!(handed, Ok(()));
        assert_eq!(appends.load(Ordering::SeqCst), landed);
        board.post(&stepper, &wired.health);
        let shown: Value = serde_json::from_slice(&board.shown.bytes()).expect("a document");
        let rows = shown["sources"].as_array().expect("the rows").iter();
        let kinds = rows.map(|row| (&row["source"], row.get("append_failure_kind")));
        let (triage, intake) = (Value::from("triage"), Value::from("intake"));
        let expected = [(&triage, Some(&kind)), (&intake, Some(&Value::Null))];
        assert_eq!(kinds.collect::<Vec<_>>(), expected);
    };
    let file = support::spool_file(&case.layout());
    let ceiling = i64::try_from((START << 20) + (1 << 20)).expect("a position");
    let planted = file.execute(
        "INSERT INTO source (name, last, acked) VALUES (?1, ?2, ?2)",
        rusqlite::params![b"triage", ceiling],
    );
    planted.expect("a source at its ceiling");
    passed(0, "refused".into());
    let lifted = file.execute("DELETE FROM source WHERE name = ?1", [b"triage"]);
    assert_eq!(lifted, Ok(1), "the ceiling is lifted");
    passed(2, Value::Null);
    passed(2, Value::Null);
    let read = wired.opened.spool.read(&triage(), Position::START, 8);
    let read = read.expect("the deliveries");
    let ids = read.arrivals().iter().map(|one| one.correlation_id());
    assert_eq!(ids.collect::<Vec<_>>(), own.map(Some));
    drop((board, stepper, file, wired));
    case.finish();
}

#[test]
fn a_failed_mark_ends_the_loop_ahead_of_that_pass_s_step() {
    let (case, clock) = (Case::new("start-unstepped"), StoreClock::at(START));
    let leaves = watched(sandbox(&case.layout()), false, |sandbox| {
        fs::rename(sandbox, sandbox.with_file_name("aside")).expect("the directory leaves");
    });
    let steps = Arc::new(AtomicUsize::new(0));
    let (away, counted) = (sandbox(&case.layout()), Arc::clone(&steps));
    let stops = support::stops(move |stop| {
        if matches!(stop, Stop::Stepped(_)) && !away.exists() {
            counted.fetch_add(1, Ordering::SeqCst);
        }
        leaves(stop);
    });
    let status = served(
        case.root(),
        &clock,
        on_launch(),
        vec![posts()],
        stops,
        &Slot::default(),
    );
    assert_eq!(status, 1, "the failed mark ends the loop");
    assert!(!sandbox(&case.layout()).exists(), "the directory left");
    let steps = steps.load(Ordering::SeqCst);
    assert_eq!(steps, 0, "steps behind the failed mark");
    case.finish();
}

#[test]
fn a_paused_store_s_result_is_handed_over_and_the_loop_s_append_calls_no_wake() {
    configured::close_inherited();
    let (case, clock) = (Case::new("start-paused"), StoreClock::at(START));
    let wired = configured::wired(&case, configured::names(), on_launch());
    let wired = wired.expect("the configured root wires");
    let jobs = wired.agent.as_ref().and_then(|made| made.jobs.clone());
    let jobs = jobs.expect("the adapter");
    let instance = jobs.provision(task(), Timestamp::from_millis(START + 1));
    let submitted = jobs.submit(instance.expect("an instance"), run_id(1), &[COMMAND_V1]);
    submitted.expect("the job is recorded");
    drop(wired);
    support::pause(&case.layout(), &clock);
    let (keys, wakes) = (support::keys(), Arc::new(AtomicUsize::new(0)));
    let (client, counted) = (Client::new(&keys), Arc::clone(&wakes));
    let wait = configured::wait(&keys, Vec::new());
    let mut host = support::host(&clock, wait, support::no_stops());
    host.wake = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    host.on_launch = on_launch();
    let status = configured::entry(case.root(), host, &client.program(), configured::names());
    assert_eq!(status, 0);
    assert_eq!(appended(&case.layout()), 1, "the result alone");
    assert_eq!(job(&sandbox(&case.layout())), ["job", "result", "sent"]);
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        0,
        "a paused store runs no task"
    );
    client.finish();
    case.finish();
}

#[test]
fn a_start_that_is_refused_or_not_configured_makes_no_sandbox_directory() {
    configured::close_inherited();
    let case = Case::new("start-sandbox-none");
    let start = |names| configured::wired(&case, names, on_launch());
    let dir = sandbox(&case.layout());
    let unconfigured = start(tod::serve::agent::Names::default()).is_some();
    assert!(unconfigured, "an unconfigured start");
    assert!(!dir.exists(), "an unconfigured start makes none");
    let refused = start(configured::names()).is_none();
    assert!(refused, "the root holds intake alone");
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"));
    assert!(!dir.exists(), "a refused root is left as it stood");
    case.finish();
}
