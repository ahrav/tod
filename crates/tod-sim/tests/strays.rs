use std::collections::BTreeMap;

use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::knots::TIED;
use tod_sim::roles::strays::Form;
use tod_sim::roles::tasks::witness::SEND_DENIED;
use tod_sim::roles::{FOUND_STALE, FOUND_UNREPEATED, PLAN_REFUSED, PLAN_STALE, PLAN_UNREPEATED};
use tod_sim::scenarios::refusals::I2_FAILED;
use tod_sim::scenarios::strays::{I3_CROSSED, I3_PAGED, I3_TWIN, I4_KNOT};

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
    let unmet: Vec<&str> = Form::ALL
        .into_iter()
        .filter(|form| !matches!(form, Form::BindCompletion | Form::StepNamed))
        .map(Form::name)
        .filter(|name| answered[name] == 0)
        .collect();
    assert_eq!(unmet, Vec::<&str>::new(), "{answered:?}");
    assert_eq!(answered[Form::StepNamed.name()], 0, "{answered:?}");
}

#[test]
fn every_dev_seed_passes_beside_a_completion_that_names_another_task() {
    let forms = [Form::StepNamed, Form::StepCompletion].map(Form::name);
    let counted = swept(I3_CROSSED, &forms);
    assert!(counted[forms[0]] >= 16, "{counted:?}");
    assert!(counted[forms[1]] >= 8, "{counted:?}");
}

#[test]
fn every_dev_seed_judges_a_registration_beside_a_page_of_others_and_beside_a_twin() {
    for name in [I3_PAGED, I3_TWIN] {
        let mut judged = 0;
        for seed in SWEEP_SEEDS {
            let report = run(name, seed, Oracle::On);
            let text = report.failure_text().unwrap_or_default();
            assert_eq!(report.failure, None, "{name} seed {seed}: {text}");
            judged += report.premises.get("registration").copied().unwrap_or(0);
        }
        assert!(judged >= 64, "{name}: {judged} registrations judged");
    }
}

#[test]
fn every_dev_seed_holds_each_plan_refusal_at_the_last_new_read_of_its_call() {
    let counted = swept(I2_FAILED, &[PLAN_REFUSED, PLAN_STALE, PLAN_UNREPEATED]);
    assert!(counted[PLAN_REFUSED] >= 256, "{counted:?}");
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
    let counted = swept(I4_KNOT, &[TIED, SEND_DENIED]);
    assert!(counted[TIED] >= 64, "{counted:?}");
    assert!(counted[SEND_DENIED] >= 8, "{counted:?}");
}
