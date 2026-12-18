use std::collections::BTreeMap;

use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::strays::Form;
use tod_sim::scenarios::strays::{I1_STRAY, I3_UNBOUND, cases};

fn run(name: &str, seed: u64, oracle: Oracle) -> Report {
    let cases = cases();
    let case = cases
        .iter()
        .find(|case| case.name == name)
        .expect("a listed case");
    (case.run)(seed, oracle)
}

fn swept(name: &str) -> BTreeMap<&'static str, u64> {
    let mut answered = BTreeMap::new();
    for seed in SWEEP_SEEDS {
        let judged = run(name, seed, Oracle::On);
        let text = judged.failure_text().unwrap_or_default();
        assert_eq!(judged.failure, None, "{name} seed {seed}: {text}");
        for form in Form::ALL {
            let count = judged.witnesses.get(form.name()).copied().unwrap_or(0);
            *answered.entry(form.name()).or_insert(0) += count;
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
    let answered = swept(I1_STRAY);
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
fn every_dev_seed_passes_where_completions_name_no_task_and_a_bind_takes_one() {
    let answered = swept(I3_UNBOUND);
    let bound = answered[Form::BindCompletion.name()];
    assert!(bound >= 8, "{bound} binds of an unbound completion");
}
