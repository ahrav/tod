use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use tod::serve::agent::{self, OnLaunch};
use tod::serve::run::{Stepped, Woke};
use tod_core::ports::clock::Clock;
use tod_core::ports::model_access::{ModelFault, ProviderRequest};
use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::records::{
    Alert, CorrelationId, Cost, EventStatus, Key, ModelVersion, TaskState, Timestamp, WorkerId,
};
use tod_core::verbs::{LEASE_TERM_MS, RESTART_BOUND};
use tod_kernel::{EndCause, Kernel, PassKind};

use crate::configured::{self, BODY, Client, Door, MODEL, PRICE_IN, PRICE_OUT, Phase};
use crate::support::{self, Case, Log, START, StoreClock};

const EMPTY: &[u8] = br#"{"v":1,"feed":"dst","id":"empty","body":null}"#;

fn posts() -> Vec<Phase<'static>> {
    vec![Box::new(|door| {
        let answer = door.post("/v1/intake", EMPTY);
        assert_eq!(support::parts(&answer).0, "HTTP/1.1 202 Accepted");
    })]
}

#[test]
fn a_session_s_calls_read_the_model_and_the_scope_s_spend_holds_their_charge() {
    let (case, clock) = (Case::new("start-calls"), StoreClock::at(START));
    let client = configured::served(&case, &clock, "calls 2", configured::names(), posts());
    let records = support::open_records(&case.layout(), &clock);
    let tasks = support::tasks(&records);
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(tasks[0].state, TaskState::Done, "each call read the answer");
    let scope = configured::registered(&records, "triage").1.id;
    let spend = records.get(&Key::Spend(scope)).expect("a read");
    let Some(Record::Spend(spend)) = spend.map(|row| row.into_record()) else {
        panic!("the triage scope's spend");
    };
    let charge = 2 * (2 * PRICE_IN + 5 * PRICE_OUT);
    assert_eq!(spend.settled.billionths(), charge);
    assert_eq!(spend.holds, [], "no hold stands");
    let home = case.layout().client().to_path_buf();
    assert!(home.is_absolute(), "{}", home.display());
    let calls = client.read("calls");
    let calls: Vec<&str> = calls.lines().collect();
    assert_eq!(calls.len(), 2, "{calls:?}");
    for (call, region) in calls.iter().zip(["region-b", "region-a"]) {
        let opens = format!("{} bedrock-runtime invoke-model ", home.display());
        let ends = format!(" --region {region} --model-id {MODEL} /dev/stdout");
        assert!(call.starts_with(&opens) && call.ends_with(&ends), "{call}");
    }
    assert_eq!(client.read("bodies"), BODY.repeat(2));
    drop(records);
    client.finish();
    case.finish();
}

#[test]
fn a_call_beside_an_open_wait_of_its_run_reads_quiet_and_sends_nothing() {
    assert_eq!(agent::WAIT_BUDGET, Cost::from_billionths(0));
    let (case, clock) = (Case::new("start-quiet"), StoreClock::at(START));
    let client = configured::served(&case, &clock, "quiet", configured::names(), posts());
    let tasks = support::tasks(&support::open_records(&case.layout(), &clock));
    let states: Vec<_> = tasks.iter().map(|task| task.state).collect();
    assert_eq!(states, [TaskState::Waiting], "the call read quiet");
    assert_eq!(client.read("calls"), "", "no provider call is made");
    client.finish();
    case.finish();
}

fn ends(log: &Log) -> Vec<EndCause> {
    let steps = log.steps().into_iter();
    steps
        .filter_map(|step| match step {
            Stepped::Passed(pass) => match pass.did {
                PassKind::Ended(cause) => Some(cause),
                PassKind::Started => panic!("a run starts"),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn the_production_launch_starts_no_program_and_leaves_the_event_pending() {
    let (case, clock) = (Case::new("start-no-launch"), StoreClock::at(START));
    let (keys, log) = (support::keys(), Log::default());
    let (client, door) = (Client::new(&keys), Door::new(&keys));
    let (mut phases, seen, stepped) = (posts().into_iter(), log.clone(), clock.clone());
    let bound = usize::try_from(RESTART_BOUND).expect("a count");
    let mut raised = false;
    let wait = Box::new(move |_| {
        if let Some(phase) = phases.next() {
            phase(&door);
        } else if raised {
            return Woke::Done;
        } else {
            raised = ends(&seen).len() == bound;
            stepped.advance(LEASE_TERM_MS + 1);
        }
        Woke::Again
    });
    let mut host = support::host(&clock, wait, log.stops());
    let system = tod::serve::Host::system().expect("the production host");
    host.on_launch = system.on_launch;
    let names = configured::names();
    let status = configured::entry(case.root(), host, &client.program(), names);
    assert_eq!(status, 0);
    let ends = ends(&log);
    assert!(
        ends.iter().all(|end| *end == EndCause::NotStarted),
        "{ends:?}"
    );
    let records = support::open_records(&case.layout(), &clock);
    let events = support::events(&records);
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0].status, EventStatus::Pending);
    let tasks = support::tasks(&records);
    let states: Vec<_> = tasks.iter().map(|task| task.state).collect();
    assert_eq!(states, [TaskState::Running], "nothing ends the task");
    let worker = WorkerId::mint(Timestamp::from_millis(1), 2).expect("an id");
    let kernel = Kernel::new(support::operator_ports(&case.layout(), &clock), worker);
    let alerts = kernel.status().expect("the status").alerts.into_iter();
    let mut paced = alerts.filter(|standing| standing.recorded);
    let held =
        |alert: &Alert| matches!(alert, Alert::RestartBound { task, .. } if *task == tasks[0].id);
    assert!(
        paced.any(|standing| held(&standing.alert)),
        "the alert stands"
    );
    drop(kernel);
    assert_eq!(client.read("calls"), "", "no provider call is made");
    drop(records);
    client.finish();
    case.finish();
}

struct Stepping {
    at: AtomicU64,
    reads: AtomicUsize,
}

impl Clock for Stepping {
    fn now(&self) -> Timestamp {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Timestamp::from_millis(self.at.load(Ordering::SeqCst))
    }
}

fn until(mut done: impl FnMut() -> bool) {
    while !done() {
        std::thread::yield_now();
    }
}

fn made(case: &Case, client: std::path::PathBuf, clock: &Arc<Stepping>) -> agent::Made {
    configured::close_inherited();
    let agent = agent::judged(configured::names()).expect("the names stand");
    let agent = agent.expect("a configured service");
    let unchanged: OnLaunch = Arc::new(|launch| launch);
    let made = agent.made(&unchanged, client, case.root(), clock.clone());
    made.expect("the site makes its three values")
}

fn forwarded(made: &agent::Made, call: u128) -> Result<(), ModelFault> {
    let model = ModelVersion::new(MODEL).expect("a model");
    let id = CorrelationId::mint(Timestamp::from_millis(1), call).expect("an id");
    let request = ProviderRequest {
        body: BODY.as_bytes(),
        model: &model,
        max_output: agent::MAX_OUTPUT,
    };
    let answer = made.model_access.forward(id, &request);
    answer.map(drop).map_err(|error| error.fault())
}

fn stepping() -> Arc<Stepping> {
    Arc::new(Stepping {
        at: AtomicU64::new(START),
        reads: AtomicUsize::new(0),
    })
}

#[test]
fn each_region_admits_its_units_once_in_the_service_s_window() {
    let (case, clock) = (Case::new("start-window"), stepping());
    let client = Client::new(&support::keys());
    let made = made(&case, client.program(), &clock);
    let call = |id| forwarded(&made, id);
    assert_eq!([call(1), call(2)], [Ok(()), Ok(())], "one call a region");
    assert_eq!(call(3), Err(ModelFault::Overloaded), "both are full");
    clock.at.store(START + 104_999, Ordering::SeqCst);
    assert_eq!(call(4), Err(ModelFault::Overloaded), "inside the window");
    clock.at.store(START + 105_000, Ordering::SeqCst);
    assert_eq!(call(5), Ok(()), "behind the window");
    client.finish();
    case.finish();
}

#[test]
fn one_provider_call_ends_at_the_service_s_deadline() {
    let case = Case::new("start-deadline");
    let (client, begun) = (case.root().join("client"), case.root().join("begun"));
    let script = format!(
        "#!/bin/sh\n: > '{}'\nexec /bin/sleep 600\n",
        begun.display()
    );
    std::fs::write(&client, script).expect("the client's script");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o700);
    std::fs::set_permissions(&client, mode).expect("the client runs");
    let clock = stepping();
    let made = made(&case, client, &clock);
    let call = std::thread::spawn(move || forwarded(&made, 1));
    let reads = || clock.reads.load(Ordering::SeqCst);
    until(|| call.is_finished() || begun.exists());
    clock.at.store(START + 44_999, Ordering::SeqCst);
    let read = reads();
    until(|| call.is_finished() || reads() > read + 3);
    assert!(!call.is_finished(), "the call stands ahead of its deadline");
    clock.at.store(START + 45_000, Ordering::SeqCst);
    let read = reads();
    until(|| call.is_finished() || reads() > read + 3);
    assert!(reads() <= read + 3, "the call stands past its deadline");
    let ended = call.join().expect("the call returns");
    assert_eq!(ended, Err(ModelFault::Unknown));
    case.finish();
}
