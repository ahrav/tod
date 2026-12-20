use tod_sim::engine::witness::FENCED_TOO_LARGE;
use tod_sim::report::{Oracle, Report, SWEEP_SEEDS, sweep};
use tod_sim::roles::tasks::witness::{EDGE_COMMITTED, EDGE_TOO_LARGE, STEP_OTHER, STEP_TOO_LARGE};
use tod_sim::scenarios::bound::{I6_BOUND, I6_BOUND_NAMED, I6_EDGE, cases};

const WITNESSES: [(&str, Option<&str>); 7] = [
    (STEP_TOO_LARGE, Some(I6_BOUND)),
    (FENCED_TOO_LARGE, Some(I6_BOUND)),
    (STEP_OTHER, Some(I6_BOUND)),
    (STEP_TOO_LARGE, Some(I6_BOUND_NAMED)),
    (STEP_OTHER, Some(I6_BOUND_NAMED)),
    (EDGE_TOO_LARGE, Some(I6_EDGE)),
    (EDGE_COMMITTED, Some(I6_EDGE)),
];

const ORACLE_SEED: u64 = 7;

const SEARCH_BOUND: u64 = 1024;

#[path = "support/search.rs"]
mod search;

fn first_runs_pass(name: &str, witnesses: &[&str]) {
    let cases = cases();
    let case = cases.iter().find(|case| case.name == name);
    let case = case.expect("a case of the bound");
    for witness in witnesses {
        let premise = format!("a run of {name} that counts {witness}");
        let counts = |seed: u64| {
            let report = (case.run)(seed, Oracle::On);
            let counted = report.witnesses.get(witness);
            counted.is_some_and(|count| *count > 0).then_some(report)
        };
        let (seed, report) = search::first_seed(0..SEARCH_BOUND, &premise, counts);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{witness}, seed {seed}: {text}");
    }
}

fn run(seed: u64) -> Report {
    let [case, ..] = &cases()[..] else {
        panic!("the bound's cases");
    };
    (case.run)(seed, Oracle::On)
}

#[test]
fn every_dev_seed_passes_beside_its_step_at_the_bound_s_edge() {
    let [.., case] = &cases()[..] else {
        panic!("the bound's cases");
    };
    for seed in SWEEP_SEEDS {
        let report = (case.run)(seed, Oracle::On);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
    }
    first_runs_pass(I6_EDGE, &[EDGE_TOO_LARGE, EDGE_COMMITTED]);
}

#[test]
fn every_dev_seed_passes_beside_its_park_that_names_a_wait() {
    let [_, case, _] = &cases()[..] else {
        panic!("the bound's cases");
    };
    for seed in SWEEP_SEEDS {
        let report = (case.run)(seed, Oracle::On);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
    }
    first_runs_pass(I6_BOUND_NAMED, &[STEP_TOO_LARGE]);
}

#[test]
fn dev_seeds_reach_both_answers_of_a_step_over_the_bound() {
    let found = sweep(&cases(), ORACLE_SEED, &WITNESSES, &[("answered", I6_BOUND)]);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// A step and a park of 63 intents hold more entries than a transaction takes. Each run passes: the kernel
/// answers `TooLarge` or an error of the roles' classes, stores no operation of the step, and the task goes
/// on to its planned rows.
#[test]
fn every_dev_seed_passes_beside_its_steps_over_the_bound() {
    for seed in SWEEP_SEEDS {
        let report = run(seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
    }
    first_runs_pass(I6_BOUND, &[STEP_TOO_LARGE]);
}
