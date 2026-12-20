use tod_sim::engine::witness::{
    BIND_REFUSED, FINISH_COUNTED, FINISH_FULL, FINISH_REFUSED, MARK_REFUSED, STEP_REFUSED,
    WALK_BIND, WALK_MARK,
};
use tod_sim::report::{Oracle, Report, SWEEP_SEEDS, sweep};
use tod_sim::roles::operator::witness::{HUNG, NARROWED, PAUSED, RESTORED, SPANNED, UNHUNG};
use tod_sim::roles::reviewer::witness as review;
use tod_sim::roles::tasks::witness::{BIND_HELD, SEND_DENIED};
use tod_sim::roles::{
    BIND_TOO_LARGE, FINISH_BLOBS, FINISH_TOO_LARGE, FINISH_UNPROVEN, FINISH_UNVERIFIED,
    MARK_TOO_LARGE,
};
use tod_sim::scenarios::authority::{
    I4, I4_LINKS, I4_NONE_KIND, I4_NONE_ORIGIN, I4_ROOM, I4_SPAN, I4_SWING, SWAY, cases,
};
use tod_sim::slot::{COMPOSED, REREAD};

#[path = "support/search.rs"]
mod search;

const WITNESSES: [(&str, Option<&str>); 36] = [
    (PAUSED, Some(I4)),
    (NARROWED, Some(I4)),
    (RESTORED, Some(I4)),
    (BIND_HELD, Some(I4)),
    (SEND_DENIED, Some(I4)),
    (HUNG[0], Some(I4_SPAN)),
    (HUNG[1], Some(I4_SPAN)),
    (UNHUNG, Some(I4_SPAN)),
    (SPANNED, Some(I4_SPAN)),
    (BIND_TOO_LARGE, Some(I4_SPAN)),
    (MARK_TOO_LARGE, Some(I4_SPAN)),
    (review::DISPUTED, Some(I4_ROOM)),
    (review::VERIFIED, Some(I4_ROOM)),
    (review::NARROWED[0], Some(I4_ROOM)),
    (review::NARROWED[1], Some(I4_ROOM)),
    (review::WIDENED[0], Some(I4_ROOM)),
    (review::WIDENED[1], Some(I4_ROOM)),
    (review::TURNED, Some(I4_ROOM)),
    (FINISH_COUNTED, Some(I4_ROOM)),
    (FINISH_FULL, Some(I4_ROOM)),
    (FINISH_UNPROVEN, Some(I4_ROOM)),
    (review::STRIPPED, Some(I4_LINKS)),
    (review::DOUBLED, Some(I4_LINKS)),
    (review::ATTACHED, Some(I4_LINKS)),
    (review::UNSETTLED, Some(I4_LINKS)),
    (review::CONTESTED, Some(I4_LINKS)),
    (review::WITHDRAWN, Some(I4_LINKS)),
    (review::DRAWN, Some(I4_LINKS)),
    (review::SETTLED, Some(I4_LINKS)),
    (FINISH_BLOBS, Some(I4_LINKS)),
    (FINISH_UNVERIFIED, Some(I4_LINKS)),
    (review::SWUNG, Some(I4_SWING)),
    (review::PLANTED, Some(I4_NONE_ORIGIN)),
    (review::UPROOTED, Some(I4_NONE_ORIGIN)),
    (review::SWAYED, Some(I4_NONE_ORIGIN)),
    (review::SWAYED, Some(I4_NONE_KIND)),
];

const ORACLE_SEED: u64 = 7;

const SEARCH_BOUND: u64 = 1024;

const FAR_BOUND: u64 = 8192;

fn run_case(name: &str, seed: u64) -> Report {
    let cases = cases();
    let case = cases.iter().find(|case| case.name == name);
    (case.expect("a listed case").run)(seed, Oracle::On)
}

fn run(seed: u64) -> Report {
    run_case(I4, seed)
}

fn first_run_counting_in(name: &str, witness: &str) -> (u64, Report) {
    let premise = format!("a run of {name} that counts {witness}");
    let counts = |seed: u64| {
        let report = run_case(name, seed);
        let counted = report.witnesses.get(witness);
        counted.is_some_and(|count| *count > 0).then_some(report)
    };
    search::first_seed(0..SEARCH_BOUND, &premise, counts)
}

fn first_runs_pass(name: &str, witnesses: &[&str]) {
    for witness in witnesses {
        let (seed, report) = first_run_counting_in(name, witness);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(
            report.failure, None,
            "{name}, {witness}, seed {seed}: {text}"
        );
    }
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

/// A bind and a mark whose walk read the source's scope under the first ladder and then that ladder's last
/// rung under the second hold more rows than a transaction takes, on rows that no one state of the store
/// held together. The kernel plans such a verb again, so the run passes and no role meets `TooLarge`. The
/// seed of each premise is found by a search, as the seed moves when a verb gains a port call.
#[test]
fn the_first_bind_and_the_first_mark_that_walk_across_two_moved_rows_pass() {
    for witness in [WALK_BIND, WALK_MARK] {
        let (seed, report) = first_run_counting_in(I4_SPAN, witness);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{witness}, seed {seed}: {text}");
    }
}

#[test]
fn every_dev_seed_of_the_span_case_passes_and_takes_each_hung_row_back() {
    for seed in SWEEP_SEEDS {
        let report = run_case(I4_SPAN, seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
        let hung = count(HUNG[0]) + count(HUNG[1]) + count(SPANNED);
        assert_eq!(hung, count(UNHUNG), "seed {seed}");
    }
}

#[test]
fn the_first_finish_that_a_chain_past_the_bound_refuses_passes() {
    let (seed, report) = first_run_counting_in(I4_SPAN, FINISH_TOO_LARGE);
    let text = report.failure_text().unwrap_or_default();
    assert_eq!(report.failure, None, "seed {seed}: {text}");
}

#[test]
fn every_dev_seed_of_the_room_case_passes_and_puts_each_moved_row_back() {
    for name in [I4_ROOM] {
        for seed in SWEEP_SEEDS {
            let report = run_case(name, seed);
            let text = report.failure_text().unwrap_or_default();
            assert_eq!(report.failure, None, "{name}, seed {seed}: {text}");
            let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
            let (disputed, turned) = (count(review::DISPUTED), count(review::TURNED));
            assert_eq!(
                disputed + turned,
                count(review::VERIFIED),
                "{name}, seed {seed}"
            );
            let narrowed = count(review::NARROWED[0]) + turned;
            assert_eq!(narrowed, count(review::WIDENED[0]), "{name}, seed {seed}");
            let narrowed = count(review::NARROWED[1]);
            assert_eq!(narrowed, count(review::WIDENED[1]), "{name}, seed {seed}");
            assert_eq!(
                count(FINISH_FULL) > 0,
                name == I4_ROOM && count(FINISH_COUNTED) > 0
            );
            let judged = report.premises.get("finished").copied().unwrap_or(0);
            assert!(judged >= count(FINISH_COUNTED), "{name}, seed {seed}");
        }
    }
}

#[test]
fn every_dev_seed_of_the_links_case_passes_and_puts_each_blob_and_each_result_back() {
    links_case_puts_back(I4_LINKS);
}

fn links_case_puts_back(name: &str) {
    for seed in SWEEP_SEEDS {
        let report = run_case(name, seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
        let malformed = count(review::STRIPPED) + count(review::DOUBLED);
        assert_eq!(malformed, count(review::ATTACHED), "seed {seed}");
        let unsettled = count(review::UNSETTLED) + count(review::DISPUTED) + count(review::TURNED);
        assert_eq!(unsettled, count(review::VERIFIED), "seed {seed}");
        let contested = count(review::CONTESTED);
        assert_eq!(contested, count(review::WITHDRAWN), "seed {seed}");
        let drawn = count(review::DRAWN);
        assert!(drawn <= 1 && drawn == count(review::SETTLED), "seed {seed}");
        let cases = cases();
        let case = cases.iter().find(|case| case.name == name);
        let plain = (case.expect("a listed case").run)(seed, Oracle::Off);
        assert_eq!(plain.failure, None, "seed {seed} with the oracle off");
        assert_eq!(plain.digest(), report.digest(), "seed {seed}");
    }
    first_runs_pass(name, &[FINISH_BLOBS, FINISH_UNVERIFIED]);
}

#[test]
fn every_dev_seed_of_the_swing_case_passes_and_withdraws_each_contest() {
    for seed in SWEEP_SEEDS {
        let report = run_case(I4_SWING, seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
        let contested = count(review::CONTESTED);
        assert_eq!(contested, count(review::WITHDRAWN), "seed {seed}");
        assert!(
            count(review::SWUNG) <= contested * u64::from(SWAY),
            "seed {seed}"
        );
        let cases = cases();
        let case = cases.iter().find(|case| case.name == I4_SWING);
        let plain = (case.expect("a listed case").run)(seed, Oracle::Off);
        assert_eq!(plain.failure, None, "seed {seed} with the oracle off");
        assert_eq!(plain.digest(), report.digest(), "seed {seed}");
    }
    first_runs_pass(I4_SWING, &[review::SWUNG]);
}

#[test]
fn every_dev_seed_passes_where_no_link_counts_beside_two_owner_links_in_turn() {
    pair_case_uproots(I4_NONE_ORIGIN);
}

#[test]
fn every_dev_seed_passes_where_no_link_counts_beside_two_judges_links_in_turn() {
    pair_case_uproots(I4_NONE_KIND);
}

fn pair_case_uproots(name: &str) {
    for seed in SWEEP_SEEDS {
        let report = run_case(name, seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{name}, seed {seed}: {text}");
        let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
        let planted = count(review::PLANTED);
        assert_eq!(planted, count(review::UPROOTED), "{name}, seed {seed}");
        assert!(
            count(review::SWAYED) <= planted * u64::from(SWAY),
            "{name}, seed {seed}"
        );
        let cases = cases();
        let case = cases.iter().find(|case| case.name == name);
        let plain = (case.expect("a listed case").run)(seed, Oracle::Off);
        assert_eq!(
            plain.failure, None,
            "{name}, seed {seed} with the oracle off"
        );
        assert_eq!(plain.digest(), report.digest(), "{name}, seed {seed}");
    }
    first_runs_pass(name, &[review::SWAYED, FINISH_BLOBS]);
}

#[test]
fn a_finish_that_no_state_admits_passes_by_the_reads_of_its_plan() {
    for name in [I4_NONE_ORIGIN, I4_SWING] {
        let premise = format!("a run of {name} with a finish that the composed view accepts");
        let composed = |seed: u64| {
            let report = run_case(name, seed);
            report.accepted.contains_key(COMPOSED).then_some(report)
        };
        let (seed, report) = search::first_seed(0..FAR_BOUND, &premise, composed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{name}, seed {seed}: {text}");
        let accepted = [REREAD, COMPOSED].map(|rule| report.accepted.get(rule).copied());
        assert!(accepted[0] >= accepted[1], "{name}, seed {seed}");
    }
}

#[test]
fn the_first_finish_that_the_store_refuses_on_a_scope_key_and_on_a_result_key_passes() {
    for (name, witness) in [(I4_ROOM, STEP_REFUSED), (I4_LINKS, FINISH_REFUSED)] {
        let (seed, report) = first_run_counting_in(name, witness);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{witness}, seed {seed}: {text}");
    }
}
