use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::waits::witness::{PARK_ASLEEP, PARK_WOKEN};
use tod_sim::scenarios::replies::{I6_REPLY, cases};

fn run(seed: u64, oracle: Oracle) -> Report {
    let [case] = &cases()[..] else {
        panic!("one case");
    };
    assert_eq!(case.name, I6_REPLY);
    (case.run)(seed, oracle)
}

#[test]
fn every_dev_seed_passes_and_a_park_beside_a_settled_wait_leaves_its_task_pending() {
    let mut woken = 0;
    for seed in SWEEP_SEEDS {
        let judged = run(seed, Oracle::On);
        let text = judged.failure_text().unwrap_or_default();
        assert_eq!(judged.failure, None, "seed {seed}: {text}");
        assert_eq!(judged.witnesses.get(PARK_ASLEEP), None, "seed {seed}");
        woken += judged.witnesses.get(PARK_WOKEN).copied().unwrap_or(0);
        let plain = run(seed, Oracle::Off);
        assert_eq!(plain.failure, None, "seed {seed} with the oracle off");
        assert_eq!(plain.digest(), judged.digest(), "seed {seed}");
    }
    assert!(woken >= 8, "{woken} parks stored their task Pending");
}
