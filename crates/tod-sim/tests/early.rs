use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::waits::witness::{PARK_BESIDE_REFUSED, PARK_BESIDE_TAKEN};
use tod_sim::scenarios::early::{I3_PARK, cases};

fn run(seed: u64, oracle: Oracle) -> Report {
    let [case] = &cases()[..] else {
        panic!("one case");
    };
    assert_eq!(case.name, I3_PARK);
    (case.run)(seed, oracle)
}

#[test]
fn every_dev_seed_passes_and_no_park_beside_a_pending_completion_commits() {
    let mut refused = 0;
    for seed in SWEEP_SEEDS {
        let judged = run(seed, Oracle::On);
        let text = judged.failure_text().unwrap_or_default();
        assert_eq!(judged.failure, None, "seed {seed}: {text}");
        assert_eq!(judged.witnesses.get(PARK_BESIDE_TAKEN), None, "seed {seed}");
        refused += judged
            .witnesses
            .get(PARK_BESIDE_REFUSED)
            .copied()
            .unwrap_or(0);
        let plain = run(seed, Oracle::Off);
        assert_eq!(plain.failure, None, "seed {seed} with the oracle off");
        assert_eq!(plain.digest(), judged.digest(), "seed {seed}");
    }
    assert!(
        refused >= 8,
        "{refused} parks refused beside a pending completion"
    );
}
