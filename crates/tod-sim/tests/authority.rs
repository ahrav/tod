use tod_sim::engine::witness::{BIND_REFUSED, MARK_REFUSED};
use tod_sim::report::{Oracle, SWEEP_SEEDS, sweep};
use tod_sim::roles::operator::witness::{NARROWED, PAUSED, RESTORED};
use tod_sim::roles::tasks::witness::{BIND_HELD, SEND_DENIED};
use tod_sim::scenarios::authority::{I4, cases};

const WITNESSES: [(&str, Option<&str>); 7] = [
    (PAUSED, Some(I4)),
    (NARROWED, Some(I4)),
    (RESTORED, Some(I4)),
    (BIND_HELD, Some(I4)),
    (SEND_DENIED, Some(I4)),
    (BIND_REFUSED, Some(I4)),
    (MARK_REFUSED, Some(I4)),
];

const ORACLE_SEED: u64 = 7;

#[test]
fn dev_seeds_reach_every_witness_of_moved_authority() {
    let found = sweep(
        &cases(),
        ORACLE_SEED,
        &WITNESSES,
        &[("admitted", "sim::i4::")],
    );
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn every_dev_seed_passes_and_restores_each_move() {
    let [case] = &cases()[..] else {
        panic!("one case");
    };
    for seed in SWEEP_SEEDS {
        let report = (case.run)(seed, Oracle::On);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
        assert_eq!(
            count(PAUSED) + count(NARROWED),
            count(RESTORED),
            "seed {seed}"
        );
        assert!(report.premises["admitted"] > 0, "seed {seed}");
    }
}
