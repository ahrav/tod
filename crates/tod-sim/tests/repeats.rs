use tod_sim::engine::witness::FOUND_MOVED;
use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::scenarios::repeats::{I1_REPEAT, cases};

const SEARCH_BOUND: u64 = 1024;

fn run(seed: u64, oracle: Oracle) -> Report {
    let [case] = &cases()[..] else {
        panic!("one case");
    };
    assert_eq!(case.name, I1_REPEAT);
    (case.run)(seed, oracle)
}

#[test]
fn every_dev_seed_passes_beside_its_repeats_in_both_oracle_modes() {
    for seed in SWEEP_SEEDS {
        let judged = run(seed, Oracle::On);
        let text = judged.failure_text().unwrap_or_default();
        assert_eq!(judged.failure, None, "seed {seed}: {text}");
        let plain = run(seed, Oracle::Off);
        assert_eq!(plain.failure, None, "seed {seed} with the oracle off");
        assert_eq!(plain.digest(), judged.digest(), "seed {seed}");
    }
}

#[test]
fn the_first_run_whose_intake_meets_a_moved_found_event_passes() {
    let moved = |report: &Report| report.witnesses.get(FOUND_MOVED).is_some_and(|n| *n > 0);
    let mut runs = (0..SEARCH_BOUND).map(|seed| (seed, run(seed, Oracle::On)));
    let found = runs.find(|(_, report)| moved(report));
    let (seed, report) = found
        .unwrap_or_else(|| panic!("no seed of 0 to {} counts {FOUND_MOVED}", SEARCH_BOUND - 1));
    let text = report.failure_text().unwrap_or_default();
    assert_eq!(report.failure, None, "seed {seed}: {text}");
    assert!(report.premises["i1_c"] > 0, "seed {seed}");
}
