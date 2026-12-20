use std::collections::BTreeMap;

use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::knots::TIED;
use tod_sim::roles::strays::Form;
use tod_sim::roles::tasks::witness::SEND_DENIED;
use tod_sim::roles::{FOUND_STALE, FOUND_UNREPEATED, PLAN_REFUSED, PLAN_STALE, PLAN_UNREPEATED};
use tod_sim::scenarios::refusals::I2_FAILED;
use tod_sim::scenarios::strays::{I3_CROSSED, I3_PAGED, I4_KNOT};

const SEARCH_BOUND: u64 = 1024;

#[path = "support/search.rs"]
mod search;

fn first_runs_pass(name: &str, counters: &[&str]) {
    for counter in counters {
        let premise = format!("a run of {name} that counts {counter}");
        let counts = |seed: u64| {
            let report = run(name, seed, Oracle::On);
            let counted = report.witnesses.get(counter).copied().unwrap_or(0);
            let judged = report.premises.get(counter).copied().unwrap_or(0);
            (counted + judged > 0).then_some(report)
        };
        let (seed, report) = search::first_seed(0..SEARCH_BOUND, &premise, counts);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "{counter}, seed {seed}: {text}");
    }
}

fn run(name: &str, seed: u64, oracle: Oracle) -> Report {
    let cases = tod_sim::cases::all();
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
    let answered = swept(I2_FAILED, &Form::ALL.map(Form::name));
    let met: Vec<&str> = Form::ALL
        .into_iter()
        .filter(|form| !matches!(form, Form::BindCompletion | Form::StepNamed))
        .map(Form::name)
        .collect();
    first_runs_pass(I2_FAILED, &met);
    assert_eq!(answered[Form::StepNamed.name()], 0, "{answered:?}");
}

#[test]
fn every_dev_seed_passes_beside_a_completion_that_names_another_task() {
    let forms = [Form::StepNamed, Form::StepCompletion].map(Form::name);
    swept(I3_CROSSED, &forms);
    first_runs_pass(I3_CROSSED, &forms);
}

#[test]
fn every_dev_seed_judges_a_registration_beside_a_page_of_others() {
    for seed in SWEEP_SEEDS {
        let report = run(I3_PAGED, seed, Oracle::On);
        let text = report.failure_text().unwrap_or_default();
        assert_eq!(report.failure, None, "seed {seed}: {text}");
    }
    first_runs_pass(I3_PAGED, &["registration"]);
}

#[test]
fn every_dev_seed_holds_each_plan_refusal_at_the_last_new_read_of_its_call() {
    let counted = swept(I2_FAILED, &[PLAN_REFUSED, PLAN_STALE, PLAN_UNREPEATED]);
    first_runs_pass(I2_FAILED, &[PLAN_REFUSED]);
    assert_eq!(
        counted[PLAN_STALE] + counted[PLAN_UNREPEATED],
        0,
        "{counted:?}"
    );
}

#[test]
fn every_dev_seed_holds_each_found_answer_at_the_last_new_read_of_its_call() {
    let counted = swept(I2_FAILED, &[FOUND_STALE, FOUND_UNREPEATED]);
    assert_eq!(
        counted[FOUND_STALE] + counted[FOUND_UNREPEATED],
        0,
        "{counted:?}"
    );
}

#[test]
fn every_dev_seed_passes_beside_a_tied_chain_and_a_send_is_denied_under_one() {
    swept(I4_KNOT, &[TIED, SEND_DENIED]);
    first_runs_pass(I4_KNOT, &[TIED, SEND_DENIED]);
}
