use std::collections::BTreeMap;

use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::knots::TIED;
use tod_sim::roles::strays::Form;
use tod_sim::roles::tasks::witness::SEND_DENIED;
use tod_sim::roles::{FOUND_STALE, FOUND_UNREPEATED, PLAN_REFUSED, PLAN_STALE, PLAN_UNREPEATED};
use tod_sim::scenarios::strays::{I1_STRAY, I3_UNBOUND, I4_KNOT, cases};

fn run(name: &str, seed: u64, oracle: Oracle) -> Report {
    let cases = cases();
    let case = cases
        .iter()
        .find(|case| case.name == name)
        .expect("a listed case");
    (case.run)(seed, oracle)
}

fn swept(name: &str, counters: &[&'static str]) -> BTreeMap<&'static str, u64> {
    let mut answered = BTreeMap::new();
    for seed in SWEEP_SEEDS {
        let judged = run(name, seed, Oracle::On);
        let text = judged.failure_text().unwrap_or_default();
        assert_eq!(judged.failure, None, "{name} seed {seed}: {text}");
        for &counter in counters {
            let count = judged.witnesses.get(counter).copied().unwrap_or(0);
            *answered.entry(counter).or_insert(0) += count;
        }
        let plain = run(name, seed, Oracle::Off);
        assert_eq!(
            plain.failure, None,
            "{name} seed {seed} with the oracle off"
        );
        assert_eq!(plain.digest(), judged.digest(), "{name} seed {seed}");
    }
    answered
}

#[test]
fn every_dev_seed_passes_and_each_form_meets_its_own_answer() {
    let answered = swept(I1_STRAY, &Form::ALL.map(Form::name));
    // `Form::BindCompletion` requires an unbound completion; each completion in the plan names its task.
    let unmet: Vec<&str> = Form::ALL
        .into_iter()
        .filter(|form| *form != Form::BindCompletion)
        .map(Form::name)
        .filter(|name| answered[name] == 0)
        .collect();
    assert_eq!(unmet, Vec::<&str>::new(), "{answered:?}");
}

#[test]
fn every_dev_seed_holds_each_plan_refusal_at_the_last_new_read_of_its_call() {
    let counted = swept(I1_STRAY, &[PLAN_REFUSED, PLAN_STALE, PLAN_UNREPEATED]);
    assert!(counted[PLAN_REFUSED] >= 256, "{counted:?}");
    assert_eq!(
        counted[PLAN_STALE] + counted[PLAN_UNREPEATED],
        0,
        "{counted:?}"
    );
}

#[test]
fn every_dev_seed_holds_each_found_answer_at_the_last_new_read_of_its_call() {
    let counted = swept(I1_STRAY, &[FOUND_STALE, FOUND_UNREPEATED]);
    assert_eq!(
        counted[FOUND_STALE] + counted[FOUND_UNREPEATED],
        0,
        "{counted:?}"
    );
}

#[test]
fn every_dev_seed_passes_where_completions_name_no_task_and_a_bind_takes_one() {
    let answered = swept(I3_UNBOUND, &Form::ALL.map(Form::name));
    let bound = answered[Form::BindCompletion.name()];
    assert!(bound >= 8, "{bound} binds of an unbound completion");
}

#[test]
fn every_dev_seed_passes_beside_a_tied_chain_and_a_send_is_denied_under_one() {
    let counted = swept(I4_KNOT, &[TIED, SEND_DENIED]);
    assert!(counted[TIED] >= 64, "{counted:?}");
    assert!(counted[SEND_DENIED] >= 8, "{counted:?}");
}
