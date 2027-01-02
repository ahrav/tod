use tod_sim::engine::witness::{
    BIND_REFUSED, FINISH_COUNTED, FINISH_FULL, MARK_REFUSED, STEP_REFUSED, STORE_REFUSED,
};
use tod_sim::report::{Oracle, Report, SWEEP_SEEDS, sweep};
use tod_sim::roles::operator::witness::{HUNG, NARROWED, PAUSED, RESTORED, SPANNED, UNHUNG};
use tod_sim::roles::reviewer::witness as review;
use tod_sim::roles::tasks::witness::{BIND_HELD, SEND_DENIED};
use tod_sim::roles::{BIND_TOO_LARGE, FINISH_TOO_LARGE, FINISH_UNPROVEN, MARK_TOO_LARGE};
use tod_sim::scenarios::authority::{I4, I4_ROOM, I4_SPAN, cases};

#[path = "support/search.rs"]
mod search;

const WITNESSES: [(&str, Option<&str>); 21] = [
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
];

const ORACLE_SEED: u64 = SWEEP_SEEDS.start;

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
    let premise = format!("a run of {name} with the oracle on that counts {witness}");
    let counts = |seed: u64| {
        let report = run_case(name, seed);
        let count = report.witnesses.get(witness).copied().unwrap_or(0);
        (count > 0).then_some(report)
    };
    search::first_seed(0..SEARCH_BOUND, &premise, counts)
}

fn first_run_counting_or_failing_in(name: &str, witness: &str) -> (u64, Report) {
    let premise = format!("a run of {name} with the oracle on that counts {witness} or fails");
    let found = |seed: u64| {
        let report = run_case(name, seed);
        let count = report.witnesses.get(witness).copied().unwrap_or(0);
        (count > 0 || report.failure.is_some()).then_some(report)
    };
    search::first_seed(0..SEARCH_BOUND, &premise, found)
}

fn first_run_counting(witness: &str) -> (u64, Report) {
    first_run_counting_in(I4, witness)
}

#[test]
fn each_case_of_the_file_is_listed_under_the_invariant_of_its_name() {
    for case in cases() {
        let named = case.name.split("::").nth(1);
        let listed = format!("i{}", case.invariant);
        assert_eq!(named, Some(listed.as_str()), "{}", case.name);
    }
}

#[test]
fn dev_seeds_reach_every_witness_of_moved_authority() {
    let premises = [("admitted", "sim::i4::"), ("effect_entries", "sim::i4::")];
    let found = sweep(&cases(), ORACLE_SEED, &WITNESSES, &premises);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn every_dev_seed_passes_and_restores_each_move() {
    let cases = cases();
    let case = cases.iter().find(|case| case.name == I4);
    let case = case.expect("a listed case");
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
        let off = (case.run)(seed, Oracle::Off);
        let text = off.failure_text().unwrap_or_default();
        assert_eq!(off.failure, None, "seed {seed}, the oracle off: {text}");
        assert_eq!(off.digest(), report.digest(), "seed {seed}");
        assert_eq!(off.witnesses, report.witnesses, "seed {seed}");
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
fn the_first_run_with_a_refusal_on_the_store_s_scope_key_passes() {
    let (seed, report) = first_run_counting(STORE_REFUSED);
    let text = report.failure_text().unwrap_or_default();
    assert_eq!(report.failure, None, "seed {seed}: {text}");
}

#[test]
fn every_dev_seed_of_the_room_case_passes_and_puts_each_moved_row_back() {
    let cases = cases();
    let case = cases.iter().find(|case| case.name == I4_ROOM);
    let case = case.expect("a listed case");
    for seed in SWEEP_SEEDS {
        let report = run_case(I4_ROOM, seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
        let turned = count(review::TURNED);
        let disputed = count(review::DISPUTED) + turned;
        assert_eq!(disputed, count(review::VERIFIED), "seed {seed}");
        let narrowed = count(review::NARROWED[0]) + turned;
        assert_eq!(narrowed, count(review::WIDENED[0]), "seed {seed}");
        let narrowed = count(review::NARROWED[1]);
        assert_eq!(narrowed, count(review::WIDENED[1]), "seed {seed}");
        assert_eq!(count(FINISH_FULL), count(FINISH_COUNTED), "seed {seed}");
        let off = (case.run)(seed, Oracle::Off);
        let text = off.failure_text().unwrap_or_default();
        assert_eq!(off.failure, None, "seed {seed}, the oracle off: {text}");
        assert_eq!(off.digest(), report.digest(), "seed {seed}");
    }
}

#[test]
fn the_first_step_that_the_store_refuses_on_a_scope_key_passes() {
    let (seed, report) = first_run_counting_in(I4_ROOM, STEP_REFUSED);
    let text = report.failure_text().unwrap_or_default();
    assert_eq!(report.failure, None, "seed {seed}: {text}");
}

#[test]
fn every_dev_seed_of_the_span_case_passes_and_takes_each_hung_row_back() {
    let cases = cases();
    let case = cases.iter().find(|case| case.name == I4_SPAN);
    let case = case.expect("a listed case");
    for seed in SWEEP_SEEDS {
        let report = run_case(I4_SPAN, seed);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
        let count = |name: &str| report.witnesses.get(name).copied().unwrap_or(0);
        let hung = count(HUNG[0]) + count(HUNG[1]) + count(SPANNED);
        assert_eq!(hung, count(UNHUNG), "seed {seed}");
        let off = (case.run)(seed, Oracle::Off);
        let text = off.failure_text().unwrap_or_default();
        assert_eq!(off.failure, None, "seed {seed}, the oracle off: {text}");
        assert_eq!(off.digest(), report.digest(), "seed {seed}");
        assert_eq!(off.witnesses, report.witnesses, "seed {seed}");
        let sized = count(BIND_TOO_LARGE) + count(MARK_TOO_LARGE) + count(FINISH_TOO_LARGE);
        assert!(
            sized == 0 || count(SPANNED) > 0,
            "seed {seed}: {sized} size refusals in a run with no span, where LADDERS gives 58 scopes under one hung row and 64 behind a span"
        );
    }
}

#[test]
fn the_first_finish_that_a_chain_past_the_bound_refuses_passes() {
    let (seed, report) = first_run_counting_or_failing_in(I4_SPAN, FINISH_TOO_LARGE);
    let text = report.failure_text().unwrap_or_default();
    assert_eq!(report.failure, None, "seed {seed}: {text}");
    let count = report.witnesses.get(FINISH_TOO_LARGE).copied().unwrap_or(0);
    assert!(count > 0, "seed {seed}");
}
