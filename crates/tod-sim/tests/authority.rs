use tod_sim::engine::witness::{BIND_REFUSED, MARK_REFUSED, WALK_BIND, WALK_MARK};
use tod_sim::report::{Oracle, Report, SWEEP_SEEDS, sweep};
use tod_sim::roles::operator::witness::{HUNG, NARROWED, PAUSED, RESTORED, UNHUNG};
use tod_sim::roles::tasks::witness::{BIND_HELD, SEND_DENIED};
use tod_sim::scenarios::authority::{I4, I4_LADDER, cases};

const WITNESSES: [(&str, Option<&str>); 8] = [
    (PAUSED, Some(I4)),
    (NARROWED, Some(I4)),
    (RESTORED, Some(I4)),
    (BIND_HELD, Some(I4)),
    (SEND_DENIED, Some(I4)),
    (HUNG[0], Some(I4_LADDER)),
    (HUNG[1], Some(I4_LADDER)),
    (UNHUNG, Some(I4_LADDER)),
];

const ORACLE_SEED: u64 = 7;

const SEARCH_BOUND: u64 = 1024;

fn run_case(name: &str, seed: u64) -> Report {
    let cases = cases();
    let case = cases.iter().find(|case| case.name == name);
    (case.expect("a listed case").run)(seed, Oracle::On)
}

fn run(seed: u64) -> Report {
    run_case(I4, seed)
}

fn first_run_counting_in(name: &str, witness: &str) -> (u64, Report) {
    let counts = |report: &Report| {
        report
            .witnesses
            .get(witness)
            .is_some_and(|count| *count > 0)
    };
    let mut runs = (0..SEARCH_BOUND).map(|seed| (seed, run_case(name, seed)));
    let found = runs.find(|(_, report)| counts(report));
    found.unwrap_or_else(|| panic!("no seed of 0 to {} counts {witness}", SEARCH_BOUND - 1))
}

fn first_run_counting(witness: &str) -> (u64, Report) {
    first_run_counting_in(I4, witness)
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

#[test]
fn every_dev_seed_of_the_ladder_case_passes_and_takes_each_hung_row_back() {
    for seed in SWEEP_SEEDS {
        let report = run_case(I4_LADDER, seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
        assert_eq!(
            count(HUNG[0]) + count(HUNG[1]),
            count(UNHUNG),
            "seed {seed}"
        );
    }
}

/// A bind and a mark whose walk read the source's scope under the first ladder and then that ladder's last
/// rung under the second hold more rows than a transaction takes, on rows that no one state of the store
/// held together. The kernel plans such a verb again, so the run passes and no role meets `TooLarge`. The
/// seed of each premise is found by a search, as the seed moves when a verb gains a port call.
#[test]
fn the_first_bind_and_the_first_mark_that_walk_across_two_moved_rows_pass() {
    for witness in [WALK_BIND, WALK_MARK] {
        let (seed, report) = first_run_counting_in(I4_LADDER, witness);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{witness}, seed {seed}: {text}");
    }
}
