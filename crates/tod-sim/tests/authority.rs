use tod_sim::engine::witness::{BIND_REFUSED, MARK_REFUSED};
use tod_sim::report::{Oracle, Report, SWEEP_SEEDS, sweep};
use tod_sim::roles::operator::witness::{NARROWED, PAUSED, RESTORED};
use tod_sim::roles::tasks::witness::{BIND_HELD, SEND_DENIED};
use tod_sim::scenarios::authority::{I4, cases};

const WITNESSES: [(&str, Option<&str>); 5] = [
    (PAUSED, Some(I4)),
    (NARROWED, Some(I4)),
    (RESTORED, Some(I4)),
    (BIND_HELD, Some(I4)),
    (SEND_DENIED, Some(I4)),
];

const ORACLE_SEED: u64 = 7;

const SEARCH_BOUND: u64 = 1024;

fn run(seed: u64) -> Report {
    let [case] = &cases()[..] else {
        panic!("one case");
    };
    (case.run)(seed, Oracle::On)
}

fn first_run_counting(witness: &str) -> (u64, Report) {
    let counts = |report: &Report| {
        report
            .witnesses
            .get(witness)
            .is_some_and(|count| *count > 0)
    };
    let mut runs = (0..SEARCH_BOUND).map(|seed| (seed, run(seed)));
    let found = runs.find(|(_, report)| counts(report));
    found.unwrap_or_else(|| panic!("no seed of 0 to {} counts {witness}", SEARCH_BOUND - 1))
}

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
    for seed in SWEEP_SEEDS {
        let report = run(seed);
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

#[test]
fn the_first_run_with_a_refused_mark_and_with_a_refused_bind_passes() {
    for witness in [MARK_REFUSED, BIND_REFUSED] {
        let (seed, report) = first_run_counting(witness);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{witness}, seed {seed}: {text}");
        assert!(report.premises["admitted"] > 0, "{witness}, seed {seed}");
    }
}
