use std::ffi::OsString;
use std::fs::File;
use std::num::NonZeroU64;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::sync::Arc;

use tod::serve::agent::{self, Agent, Names, OnLaunch};
use tod::serve::wire::{self, Wired};
use tod::triage::judgment::Rule;
use tod_core::ports::record_store::Record;
use tod_core::records::{CorrelationId, Cost, ModelVersion, Serves, Task, TaskId, Timestamp};
use tod_core::verbs::ProviderPolicy;
use tod_model_cli::{REAP_MS, Values};

use crate::configured::{self, CAP, MODEL, PRICE_IN, PRICE_OUT, UNITS};
use crate::support::{self, Case, LINE, START, StandIn, StoreClock};

const KEYS: [&str; 9] = *support::NAMES.first_chunk().expect("nine names");

fn refused(values: &Names, key: &str, found: &str) {
    support::refused_start(values, &format!("{key}: {found}"));
}

#[test]
fn a_needed_name_that_is_absent_beside_a_set_one_ends_the_start_with_its_line() {
    for (at, key) in KEYS.into_iter().enumerate().filter(|(at, _)| *at != 1) {
        let mut values = configured::names();
        values[at] = None;
        refused(&values, key, "absent");
    }
    let mut alone = Names::default();
    alone[1] = Some("LANG=C".into());
    refused(&alone, "TOD_AGENT", "absent");
}

#[test]
fn a_value_outside_its_form_ends_the_start_with_its_line() {
    let above = "18446744073709551616";
    let rows: [(usize, &[&str]); 9] = [
        (0, &["", "agent", "/opt/agent  run", "/opt/agent "]),
        (1, &["", "LANG", "=C", "LANG=C  A=b"]),
        (2, &["", "wrap", "/usr/bin/wrap  --user"]),
        (3, &["", "-m", "file://model"]),
        (4, &["", "0", "+5", "-1", "1.5", " 7", above]),
        (
            5,
            &[
                "",
                "region-a  region-b",
                "Region",
                "region-a,region-b",
                "-a",
            ],
        ),
        (6, &["", "0", "+5", "3024", above]),
        (7, &["0", "0.5", above]),
        (8, &["0", "0.5", above]),
    ];
    for (at, texts) in rows {
        for text in texts {
            let mut values = configured::names();
            values[at] = Some(text.into());
            refused(&values, KEYS[at], "outside its form");
        }
    }
    let mut values = configured::names();
    values[3] = Some(OsString::from_vec(b"model-\xff".to_vec()));
    refused(&values, KEYS[3], "outside its form");
}

fn judged(names: Names) -> Option<Agent> {
    agent::judged(names).expect("each name stands in its form")
}

#[test]
fn the_names_give_the_values_that_the_site_takes_unchanged_and_none_of_them_configures_nothing() {
    assert_eq!(judged(Names::default()), None);
    let count = |count| NonZeroU64::new(count).expect("a count above 0");
    let words = |text: &str| text.split(' ').map(str::to_owned).collect();
    let pair = |(name, value): (&str, &str)| (name.to_owned(), value.to_owned());
    let expected = Agent {
        program: words("/opt/agent run --port {port}"),
        pairs: [("LANG", "C"), ("PORT", "{port}")].map(pair).into(),
        wrap: words("/usr/bin/wrap --user"),
        model: ModelVersion::new(MODEL).expect("a model"),
        cap: Cost::from_billionths(CAP),
        values: Values {
            price_in: count(PRICE_IN),
            price_out: count(PRICE_OUT),
            framing: 1_024,
            regions: vec!["region-b".to_owned(), "region-a".to_owned()],
            budget: UNITS,
            window_ms: count(105_000),
        },
    };
    assert_eq!(judged(configured::names()), Some(expected));
    let mut fewer = configured::names();
    fewer[1] = None;
    assert!(judged(fewer).is_some(), "the program's pairs are optional");
    let mut least = configured::names();
    least[6] = Some("3025".into());
    let least = judged(least).expect("a configured service");
    assert_eq!(least.values.budget, 3_025, "the least count in form");
}

fn wired(case: &Case, names: Names) -> Option<Wired> {
    let launch: OnLaunch = Arc::new(|_| tod_runner_child::Launch::new("/bin/cat"));
    configured::wired(case, names, launch)
}

#[test]
fn a_configured_start_holds_the_child_runner_the_policy_and_the_adapter_and_another_none() {
    configured::close_inherited();
    let case = Case::new("start-wired-fixed");
    let fixed = wired(&case, Names::default()).expect("the root wires");
    assert!(fixed.agent.is_none(), "the fixed peer and the stand-ins");
    drop(fixed);
    case.finish();
    let case = Case::new("start-wired");
    let wiring = wired(&case, configured::names()).expect("the root wires");
    let made = wiring.agent.as_ref().expect("the site's three values");
    let model = ModelVersion::new(MODEL).expect("a model");
    let goal = include_bytes!("../../goal/triage.md");
    let version = agent::version(goal, 2_000);
    let policy = ProviderPolicy::new(model.clone(), version, 2_000);
    assert_eq!(made.policy, policy);
    let quote = made.model_access.quote(&model, 10, 2_000);
    let own = PRICE_IN * (10 + 1_024) + PRICE_OUT * 2_000;
    assert_eq!(quote, Cost::from_billionths(own));
    let at = Timestamp::from_millis(1);
    let run = CorrelationId::mint(at, 1).expect("an id");
    let task = TaskId::mint(at, 2).expect("an id");
    let records = &*wiring.opened.records;
    let scope = configured::registered(records, "triage").1;
    let row = Task::new(task, Serves::Goal, scope.id, scope.compartment, at);
    crate::launch::put(records, Record::Task(row));
    let before = crate::peer::live_children();
    made.runner.submit(run, task).expect("the run is accepted");
    let children = crate::peer::live_children();
    assert_eq!(children.difference(&before).count(), 1, "one child");
    made.runner.stop(run, task).expect("the run ends");
    drop(wiring);
    case.finish();
}

#[test]
fn a_descriptor_open_across_exec_ends_a_configured_start_and_leaves_the_root_as_it_stood() {
    configured::close_inherited();
    let case = Case::new("start-inherited");
    let served = || drop(wired(&case, configured::names()).expect("a configured start"));
    served();
    let rows = || {
        let clock = StoreClock::at(START);
        support::versioned(&support::open_records(&case.layout(), &clock))
    };
    let before = rows();
    let null = File::open("/dev/null").expect("the null device");
    configured::across_exec(null.as_raw_fd(), true);
    let refused = wired(&case, configured::names());
    assert!(refused.is_none(), "the runner is not built");
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"));
    assert_eq!(rows(), before);
    drop(null);
    served();
    case.finish();
}

#[test]
fn the_instruction_version_names_the_goal_and_the_output_limit() {
    let version = agent::version(b"a goal", 2_000);
    assert_ne!(version, agent::version(b"a goal", 2_001), "another limit");
    assert_ne!(version, agent::version(b"a rule", 2_000), "another goal");
}

#[test]
fn the_deadline_with_the_client_s_start_and_reap_stands_under_the_kernel_s_bound_on_a_call() {
    let (deadline, start_and_reap) = (agent::DEADLINE_MS, 1_000 + REAP_MS);
    let bound = tod_kernel::CALL_BOUND_MS;
    assert!(deadline + start_and_reap <= bound, "{deadline} {bound}");
}

#[test]
fn of_several_names_absent_or_outside_their_form_the_line_names_the_first_of_the_nine() {
    for at in 2..KEYS.len() {
        let mut values = configured::names();
        values[at..].fill(None);
        refused(&values, KEYS[at], "absent");
    }
    for at in 0..KEYS.len() {
        let mut values = configured::names();
        values[at..KEYS.len()].fill(Some(OsString::new()));
        refused(&values, KEYS[at], "outside its form");
    }
}

fn listening(case: &Case, names: Names, port: u16, key: bool) -> Option<Wired> {
    let port = port.to_string();
    let mut line = LINE;
    line[5] = &port;
    let mut args = tod::serve::args::parse(support::words(&line)).expect("the deployment's line");
    let stand_in = StandIn::serving(&support::keys());
    let (clock, stops) = (StoreClock::at(START), support::no_stops());
    args.rule = agent::ruled(&names).expect("each name stands in its form");
    args.agent = judged(names).map(|agent| (agent, configured::child("fixed")));
    let mut reads = support::reads(&stand_in);
    if !key {
        reads.references.key = None;
    }
    let fns = support::fns();
    wire::wire(&args, case.root(), &clock.host(), &stops, reads, fns)
}

#[test]
fn a_library_caller_meets_the_refusals_of_the_entry_ahead_of_any_path() {
    assert_eq!(judged(configured::both()), judged(configured::names()));
    assert_eq!(judged(support::by_rule(None, None)), None);
    let mut alone = configured::both();
    alone[10] = None;
    let found = "agent: TOD_REPLAY: without TOD_TRIAGE".to_owned();
    assert_eq!(agent::judged(alone), Err(found));
    let (case, clock) = (Case::new("start-library"), StoreClock::at(START));
    let of = Cost::from_billionths;
    let rule = |cap| Some((of(cap), Rule::default()));
    let own = |cap| {
        let own = judged(configured::names()).expect("an agent");
        Some((Agent { cap, ..own }, configured::child("fixed")))
    };
    let log = case.root().join("said");
    let apart = "TOD_SPEND_CAP: differs between agent and rule";
    let apart = (own(of(9)), rule(8), apart);
    let zero = |agent, rule| (agent, rule, "TOD_SPEND_CAP: outside its form");
    let zeros = [
        zero(None, rule(0)),
        zero(own(of(0)), None),
        zero(own(of(0)), rule(0)),
    ];
    for (agent, rule, found) in [apart].into_iter().chain(zeros) {
        let mut args = tod::serve::args::parse(support::line()).expect("the deployment's line");
        (args.agent, args.rule) = (agent, rule);
        let stand_in = StandIn::serving(&support::keys());
        let (reads, fns, at) = (support::reads(&stand_in), support::fns(), clock.host());
        let root = case.root().join("none");
        let wired = || wire::wire(&args, &root, &at, &support::no_stops(), reads, fns).is_none();
        assert!(crate::refused_root::kept_files::captured(&log, wired));
        let said = std::fs::read_to_string(&log).expect("the diagnostic");
        assert_eq!(said, format!("tod serve: agent: {found}\n"));
        assert!(!root.exists());
    }
    case.finish();
}

#[test]
fn a_listener_refused_under_the_rule_leaves_a_fresh_root_with_no_data() {
    configured::close_inherited();
    let case = Case::new("start-rule-fresh");
    let held = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = held.local_addr().expect("its address").port();
    let mut unseen = configured::both();
    unseen[0] = Some("/run/none/agent".into());
    for (names, port, key, reason) in [
        (support::by_rule(None, None), 0, false, "listener"),
        (support::by_rule(None, None), port, true, "listener"),
        (configured::both(), 0, false, "listener"),
        (configured::both(), port, true, "listener"),
        (unseen, 0, true, "stores"),
    ] {
        assert!(listening(&case, names, port, key).is_none());
        let status = support::status(&case.layout());
        assert_eq!(status, support::unhealthy(reason), "port {port}");
        assert!(!case.layout().data().exists(), "port {port}");
    }
    case.finish();
}

#[test]
fn a_configured_start_over_a_root_of_intake_alone_names_the_root_ahead_of_the_listener() {
    configured::close_inherited();
    let case = Case::new("start-unbound");
    let held = wired(&case, Names::default())
        .expect("an unconfigured start")
        .listener;
    let rows = || {
        let clock = StoreClock::at(START);
        support::versioned(&support::open_records(&case.layout(), &clock))
    };
    let before = rows();
    let port = held.address().port();
    for (port, key) in [(0, false), (port, true)] {
        let refused = listening(&case, configured::names(), port, key);
        assert!(refused.is_none(), "port {port}, key {key}");
        let status = support::status(&case.layout());
        assert_eq!(status, support::unhealthy("stores"));
        assert_eq!(rows(), before, "port {port}, key {key}");
    }
    drop(held);
    let control = listening(&case, configured::names(), 0, true);
    assert!(control.is_none(), "the root holds intake alone");
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"), "the root alone");
    assert_eq!(rows(), before);
    case.finish();
}

#[test]
fn another_cap_is_named_ahead_of_a_listener_s_refusal() {
    configured::close_inherited();
    let case = Case::new("start-cap-behind");
    let held = wired(&case, configured::names())
        .expect("a configured start")
        .listener;
    let mut other = configured::names();
    other[4] = Some((CAP + 1).to_string().into());
    let port = held.address().port();
    for (port, key) in [(0, false), (port, true)] {
        let refused = listening(&case, configured::names(), port, key);
        assert!(refused.is_none(), "the stored cap: port {port}, key {key}");
        let status = support::status(&case.layout());
        assert_eq!(status, support::unhealthy("listener"), "port {port}");
        let refused = listening(&case, other.clone(), port, key);
        assert!(refused.is_none(), "port {port}, key {key}");
        let status = support::status(&case.layout());
        assert_eq!(status, support::unhealthy("stores"), "port {port}");
    }
    drop(held);
    assert!(listening(&case, other, 0, true).is_none(), "the control");
    let status = support::status(&case.layout());
    assert_eq!(status, support::unhealthy("stores"), "the cap alone");
    case.finish();
}
