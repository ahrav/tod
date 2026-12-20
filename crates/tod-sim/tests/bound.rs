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
    let (mut refused, mut committed) = (0, 0);
    for seed in SWEEP_SEEDS {
        let report = (case.run)(seed, Oracle::On);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        refused += report.witnesses.get(EDGE_TOO_LARGE).copied().unwrap_or(0);
        committed += report.witnesses.get(EDGE_COMMITTED).copied().unwrap_or(0);
    }
    assert!(
        refused >= 1,
        "{refused} steps of 65 entries answered TooLarge"
    );
    assert!(committed >= 1, "{committed} steps of 64 entries committed");
}

#[test]
fn every_dev_seed_passes_beside_its_park_that_names_a_wait() {
    let [_, case, _] = &cases()[..] else {
        panic!("the bound's cases");
    };
    let mut refused = 0;
    for seed in SWEEP_SEEDS {
        let report = (case.run)(seed, Oracle::On);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        refused += report.witnesses.get(STEP_TOO_LARGE).copied().unwrap_or(0);
    }
    assert!(refused >= 16, "{refused} parks answered TooLarge");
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
    let mut refused = 0;
    for seed in SWEEP_SEEDS {
        let report = run(seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        refused += report.witnesses.get(STEP_TOO_LARGE).copied().unwrap_or(0);
    }
    assert!(refused >= 32, "{refused} steps answered TooLarge");
}
