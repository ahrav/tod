use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::waits::witness::{PARK_ASLEEP, PARK_WOKEN};
use tod_sim::scenarios::replies::{I6_REPLY, cases};

const SEARCH_BOUND: u64 = 1024;

#[path = "support/search.rs"]
mod search;

fn run(seed: u64, oracle: Oracle) -> Report {
    let [case] = &cases()[..] else {
        panic!("one case");
    };
    assert_eq!(case.name, I6_REPLY);
    (case.run)(seed, oracle)
}

#[test]
fn every_dev_seed_passes_and_a_park_beside_a_settled_wait_leaves_its_task_pending() {
    for seed in SWEEP_SEEDS {
        let judged = run(seed, Oracle::On);
        let text = judged.failure_text().unwrap_or_default();
        assert_eq!(judged.failure, None, "seed {seed}: {text}");
        assert_eq!(judged.witnesses.get(PARK_ASLEEP), None, "seed {seed}");
        let plain = run(seed, Oracle::Off);
        assert_eq!(plain.failure, None, "seed {seed} with the oracle off");
        assert_eq!(plain.digest(), judged.digest(), "seed {seed}");
    }
    let premise = "a run whose park beside a settled wait stores its task Pending";
    let woken = |seed: u64| {
        let report = run(seed, Oracle::On);
        let counted = report.witnesses.get(PARK_WOKEN);
        counted.is_some_and(|count| *count > 0).then_some(report)
    };
    let (seed, report) = search::first_seed(0..SEARCH_BOUND, premise, woken);
    let text = report.failure_text().unwrap_or_default();
    assert_eq!(report.failure, None, "seed {seed}: {text}");
    assert_eq!(report.witnesses.get(PARK_ASLEEP), None, "seed {seed}");
}
