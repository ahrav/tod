use std::collections::BTreeMap;

use tod_sim::engine::witness::{
    REFUSAL_FAILED, REFUSAL_NOT_FINAL, REFUSAL_OVERTAKEN, REFUSAL_SENT_AGAIN, REFUSED_SEND,
};
use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::strays::Form;
use tod_sim::roles::tasks::witness::FAILED_AGAIN;
use tod_sim::roles::{FOUND_STALE, FOUND_UNREPEATED, KEPT_STALE};
use tod_sim::scenarios::refusals::{I2_FAILED, I2_REFUSED, cases};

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
    let counted = swept(I2_REFUSED, &counters);
    for counter in counters {
        assert!(counted[counter] >= 2, "{counter}: {counted:?}");
    }
    assert!(
        counted[REFUSAL_FAILED] < counted[REFUSED_SEND],
        "{counted:?}"
    );
}

#[test]
fn every_dev_seed_holds_each_settled_answer_at_the_last_new_read_of_its_call() {
    let counted = swept(I2_REFUSED, &[FAILED_AGAIN, FOUND_STALE, FOUND_UNREPEATED]);
    assert!(counted[FAILED_AGAIN] >= 2, "{counted:?}");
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
    let counted = swept(I2_FAILED, &counters);
    assert!(counted[REFUSAL_FAILED] >= 8, "{counted:?}");
    assert!(counted[receipt] >= 8, "{counted:?}");
    assert!(counted[finish] >= 8, "{counted:?}");
}

#[test]
fn every_dev_seed_holds_each_unleased_answer_at_the_last_new_read_of_its_call() {
    let receipt = Form::ReceiptFailed.name();
    for name in [I2_REFUSED, I2_FAILED] {
        let counted = swept(name, &[REFUSAL_FAILED, receipt, KEPT_STALE]);
        assert!(counted[REFUSAL_FAILED] >= 2, "{name}: {counted:?}");
        assert_eq!(counted[KEPT_STALE], 0, "{name}: {counted:?}");
    }
}
