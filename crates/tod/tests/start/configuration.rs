use std::ffi::OsString;
use std::fs::File;
use std::num::NonZeroU64;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::process::Command;
use std::sync::Arc;

use tod::serve::agent::{self, Agent, Names, OnLaunch};
use tod::serve::wire::{self, Wired};
use tod_core::records::{CorrelationId, Cost, ModelVersion, TaskId, Timestamp};
use tod_core::verbs::ProviderPolicy;
use tod_model_cli::Values;

use crate::configured::{self, CAP, MODEL, PRICE_IN, PRICE_OUT, UNITS};
use crate::support::{self, Case, LINE, START, StandIn, StoreClock};

const KEYS: [&str; 9] = [
    "TOD_AGENT",
    "TOD_AGENT_ENV",
    "TOD_UNIT_WRAP",
    "TOD_MODEL",
    "TOD_SPEND_CAP",
    "TOD_MODEL_REGIONS",
    "TOD_REGION_UNITS",
    "TOD_PRICE_IN",
    "TOD_PRICE_OUT",
];

fn refused(values: &Names, key: &str, found: &str) {
    let case = Case::new("start-refused");
    let mut command = Command::new(env!("CARGO_BIN_EXE_tod"));
    command.arg("serve").args(LINE).current_dir(case.root());
    for (key, value) in KEYS.into_iter().zip(values) {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    let ran = support::ran_with(command, "tod", "");
    let line = format!("tod serve: agent: {key}: {found}\n");
    assert_eq!(String::from_utf8_lossy(&ran.stderr), line);
    assert_eq!(ran.status.code(), Some(1), "{ran:?}");
    assert!(ran.stdout.is_empty(), "{ran:?}");
    assert_eq!(support::listing(case.root()), [], "{key}: {found}");
    case.finish();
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
    let expected = Agent {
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
    assert_eq!(least.values.budget, 3_025, "one call of one token fits");
}

fn wired(case: &Case, names: Names) -> Option<Wired> {
    let mut args = tod::serve::args::parse(support::line()).expect("the deployment's line");
    let stand_in = StandIn::serving(&support::keys());
    let (clock, stops) = (StoreClock::at(START), support::no_stops());
    args.agent = judged(names).map(|agent| -> (Agent, OnLaunch) {
        let launch = Arc::new(|_| tod_runner_child::Launch::new("/bin/cat"));
        (agent, launch)
    });
    let reads = support::reads(&stand_in);
    let fns = support::fns();
    wire::wire(&args, case.root(), &clock.host(), &stops, reads, fns)
}

#[test]
fn a_configured_start_holds_the_child_runner_the_policy_and_the_adapter_and_another_none() {
    configured::close_inherited();
    let case = Case::new("start-wired");
    let fixed = wired(&case, Names::default()).expect("the root wires");
    assert!(fixed.agent.is_none(), "the fixed peer and the stand-ins");
    drop(fixed);
    let wiring = wired(&case, configured::names()).expect("the root wires");
    let made = wiring.agent.as_ref().expect("the site's three values");
    let model = ModelVersion::new(MODEL).expect("a model");
    let version = agent::version(b"", 2_000);
    let policy = ProviderPolicy::new(model.clone(), version, 2_000);
    assert_eq!(made.policy, policy);
    let quote = made.model_access.quote(&model, 10, 2_000);
    let own = PRICE_IN * (10 + 1_024) + PRICE_OUT * 2_000;
    assert_eq!(quote, Cost::from_billionths(own));
    let at = Timestamp::from_millis(1);
    let run = CorrelationId::mint(at, 1).expect("an id");
    let task = TaskId::mint(at, 2).expect("an id");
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
    let fixed = || drop(wired(&case, Names::default()).expect("an unconfigured start"));
    fixed();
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
    assert_eq!(rows(), before, "a refused start extends no root");
    fixed();
    drop(null);
    drop(wired(&case, configured::names()).expect("the control wires"));
    case.finish();
}

#[test]
fn the_instruction_version_names_the_goal_and_the_output_limit() {
    let version = agent::version(b"a goal", 2_000);
    assert_ne!(version, agent::version(b"a goal", 2_001), "another limit");
    assert_ne!(version, agent::version(b"a rule", 2_000), "another goal");
    let start_and_reap = 1_000;
    assert!(agent::DEADLINE_MS + start_and_reap <= tod_kernel::CALL_BOUND_MS);
}
