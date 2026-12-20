use std::collections::BTreeMap;

use tod_sim::engine::witness::{
    REFUSAL_FAILED, REFUSAL_NOT_FINAL, REFUSAL_OVERTAKEN, REFUSAL_SENT_AGAIN, REFUSED_SEND,
};
use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::strays::Form;
use tod_sim::roles::tasks::witness::FAILED_AGAIN;
use tod_sim::roles::{FOUND_STALE, FOUND_UNREPEATED};
use tod_sim::scenarios::refusals::{I2_FAILED, cases};

const SEARCH_BOUND: u64 = 1024;

#[path = "support/search.rs"]
mod search;

fn first_runs_pass(name: &str, counters: &[&str]) {
    for counter in counters {
        let premise = format!("a run of {name} that counts {counter}");
        let counts = |seed: u64| {
            let report = run(name, seed, Oracle::On);
            let counted = report.witnesses.get(counter);
            counted.is_some_and(|count| *count > 0).then_some(report)
        };
        let (seed, report) = search::first_seed(0..SEARCH_BOUND, &premise, counts);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{counter}, seed {seed}: {text}");
    }
}

fn run(name: &str, seed: u64, oracle: Oracle) -> Report {
    let cases = cases();
    let case = cases
        .iter()
        .find(|case| case.name == name)
        .expect("a listed case");
    (case.run)(seed, oracle)
}

fn swept(name: &str, counters: &[&'static str]) -> BTreeMap<&'static str, u64> {
    let mut counted = BTreeMap::new();
    for seed in SWEEP_SEEDS {
        let judged = run(name, seed, Oracle::On);
        let text = judged.failure_text().unwrap_or_default();
        assert_eq!(judged.failure, None, "{name} seed {seed}: {text}");
        for &counter in counters {
            let count = judged.witnesses.get(counter).copied().unwrap_or(0);
            *counted.entry(counter).or_insert(0) += count;
        }
        let plain = run(name, seed, Oracle::Off);
        assert_eq!(
            plain.failure, None,
            "{name} seed {seed} with the oracle off"
        );
        assert_eq!(plain.digest(), judged.digest(), "{name} seed {seed}");
    }
    counted
}

#[test]
fn every_dev_seed_passes_and_a_refused_send_stores_failed_under_its_own_mark() {
    let counters = [
        REFUSED_SEND,
        REFUSAL_FAILED,
        REFUSAL_OVERTAKEN,
        REFUSAL_SENT_AGAIN,
        FAILED_AGAIN,
    ];
    let counted = swept(I2_FAILED, &counters);
    first_runs_pass(I2_FAILED, &counters);
    assert!(
        counted[REFUSAL_FAILED] <= counted[REFUSED_SEND],
        "{counted:?}"
    );
}

#[test]
fn every_dev_seed_holds_each_settled_answer_at_the_last_new_read_of_its_call() {
    let counted = swept(I2_FAILED, &[FAILED_AGAIN, FOUND_STALE, FOUND_UNREPEATED]);
    first_runs_pass(I2_FAILED, &[FAILED_AGAIN]);
    assert_eq!(
        counted[FOUND_STALE] + counted[FOUND_UNREPEATED],
        0,
        "{counted:?}"
    );
}

#[test]
fn every_dev_seed_passes_where_a_receipt_and_a_finish_meet_a_failed_operation() {
    let receipt = Form::ReceiptFailed.name();
    let finish = Form::FinishEarly.name();
    let counters = [REFUSAL_FAILED, REFUSAL_NOT_FINAL, receipt, finish];
    swept(I2_FAILED, &counters);
    first_runs_pass(I2_FAILED, &[REFUSAL_FAILED, receipt, finish]);
}
