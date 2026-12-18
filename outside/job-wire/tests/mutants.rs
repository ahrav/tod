use std::panic::{self, AssertUnwindSafe};

use job_wire::broken::{COMPUTE_FLAWS, FLAWS};
use job_wire::rig::{self, Make};

type Suite = fn(&Make<'_>);

fn verdict(suite: Suite, make: &Make<'_>) -> Option<String> {
    let caught = panic::catch_unwind(AssertUnwindSafe(|| suite(make))).err()?;
    let text = caught.downcast_ref::<String>().cloned();
    let text = text.or_else(|| caught.downcast_ref::<&str>().map(|text| (*text).to_owned()));
    let text = text.unwrap_or_else(|| "a panic with no text".to_owned());
    Some(
        text.lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(110)
            .collect(),
    )
}

#[test]
fn the_suites_over_each_variant() {
    let suites: [(&str, Suite); 3] = [
        ("compute", rig::compute_suite),
        ("submit", rig::submit_suite),
        ("recovery", rig::recovery_suite),
    ];
    let mut passed = Vec::new();
    for (place, (flaw, sentence)) in FLAWS.into_iter().enumerate() {
        let port = if place < COMPUTE_FLAWS {
            "compute"
        } else {
            "sandbox"
        };
        let make = move || rig::broken(flaw);
        let failures: Vec<String> = suites
            .iter()
            .filter_map(|(name, suite)| {
                verdict(*suite, &make).map(|text| format!("{name}: {text}"))
            })
            .collect();
        let line = if failures.is_empty() {
            passed.push(flaw);
            "PASSES ALL THREE".to_owned()
        } else {
            failures.join(" | ")
        };
        println!("{port} {flaw:?} [{sentence}] => {line}");
    }
    println!(
        "{} of {} variants pass the three suites: {passed:?}",
        passed.len(),
        FLAWS.len()
    );
    for (name, suite) in suites {
        assert_eq!(
            verdict(suite, &rig::sound),
            None,
            "the sound pair passes {name}"
        );
    }
    assert_eq!(passed.len(), 16, "the variants that pass the three suites");
}
