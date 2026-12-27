use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use tod::serve::agent::{self, OnLaunch};
use tod::serve::run::{Stepped, Woke};
use tod_core::ports::clock::Clock;
use tod_core::ports::model_access::{ModelFault, ProviderRequest};
use tod_core::ports::record_store::{Record, RecordStore};
use tod_core::records::{CorrelationId, EventStatus, Key, ModelVersion, TaskState, Timestamp};
use tod_kernel::{EndCause, PassKind};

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
    for (call, region) in calls.iter().zip(["region-a", "region-b"]) {
        let opens = format!("{} bedrock-runtime invoke-model ", home.display());
        let ends = format!(" --region {region} --model-id {MODEL} /dev/stdout");
        assert!(call.starts_with(&opens) && call.ends_with(&ends), "{call}");
    }
    assert_eq!(client.read("bodies"), BODY.repeat(2));
    drop(records);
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
    let (mut phases, seen) = (posts().into_iter(), log.clone());
    let wait = Box::new(move |_| {
        if let Some(phase) = phases.next() {
            phase(&door);
        } else if !ends(&seen).is_empty() {
            return Woke::Done;
        }
        Woke::Again
    });
    let host = support::host(&clock, wait, log.stops());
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

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let begun = Instant::now();
    while !done() {
        assert!(begun.elapsed() < support::DEADLINE, "{what}");
        std::thread::yield_now();
    }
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
    let clock = Arc::new(Stepping {
        at: AtomicU64::new(START),
        reads: AtomicUsize::new(0),
    });
    configured::close_inherited();
    let agent = agent::judged(configured::names()).expect("the names stand");
    let agent = agent.expect("a configured service");
    let unchanged: OnLaunch = Arc::new(|launch| launch);
    let made = agent.made(&unchanged, client, case.root(), clock.clone());
    let made = made.expect("the site makes its three values");
    let call = std::thread::spawn(move || {
        let model = ModelVersion::new(MODEL).expect("a model");
        let id = CorrelationId::mint(Timestamp::from_millis(1), 1).expect("an id");
        let (body, max_output) = (BODY.as_bytes(), agent::MAX_OUTPUT);
        let request = ProviderRequest {
            body,
            model: &model,
            max_output,
        };
        made.model_access.forward(id, &request)
    });
    until("the client starts", || begun.exists());
    clock.at.store(START + 44_999, Ordering::SeqCst);
    let read = clock.reads.load(Ordering::SeqCst);
    until("the wait reads the clock again", || {
        clock.reads.load(Ordering::SeqCst) > read + 3
    });
    assert!(!call.is_finished(), "the call stands ahead of its deadline");
    clock.at.store(START + 45_000, Ordering::SeqCst);
    let ended = call.join().expect("the call returns");
    assert_eq!(
        ended.map_err(|error| error.fault()),
        Err(ModelFault::Unknown)
    );
    case.finish();
}
