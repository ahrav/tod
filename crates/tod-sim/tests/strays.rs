use std::collections::BTreeMap;

use tod_sim::report::{Oracle, Report, SWEEP_SEEDS};
use tod_sim::roles::strays::Form;
use tod_sim::scenarios::strays::{I1_STRAY, cases};

fn run(seed: u64, oracle: Oracle) -> Report {
    let [case] = &cases()[..] else {
        panic!("one case");
    };
    assert_eq!(case.name, I1_STRAY);
    (case.run)(seed, oracle)
}

#[test]
fn every_dev_seed_passes_and_each_form_meets_its_own_answer() {
    let mut answered: BTreeMap<&str, u64> = BTreeMap::new();
    for seed in SWEEP_SEEDS {
        let judged = run(seed, Oracle::On);
        let text = judged.failure_text().unwrap_or_default();
        assert_eq!(judged.failure, None, "seed {seed}: {text}");
        for form in Form::ALL {
            let count = judged.witnesses.get(form.name()).copied().unwrap_or(0);
            *answered.entry(form.name()).or_insert(0) += count;
        }
        let plain = run(seed, Oracle::Off);
        assert_eq!(plain.failure, None, "seed {seed} with the oracle off");
        assert_eq!(plain.digest(), judged.digest(), "seed {seed}");
    }
    // `Form::BindCompletion` requires an unbound completion; each completion in the plan names its task.
    let unmet: Vec<&str> = Form::ALL
        .into_iter()
        .filter(|form| *form != Form::BindCompletion)
        .map(Form::name)
        .filter(|name| answered[name] == 0)
        .collect();
    assert_eq!(unmet, Vec::<&str>::new(), "{answered:?}");
}
