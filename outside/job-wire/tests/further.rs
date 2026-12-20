use std::panic::{self, AssertUnwindSafe};

use job_wire::broken::FLAWS;
use job_wire::further::{CASES, Uses};
use job_wire::rig::{self, Make, Subject};

fn text(caught: &(dyn std::any::Any + Send)) -> String {
    let text = caught.downcast_ref::<String>().cloned();
    let text = text.or_else(|| caught.downcast_ref::<&str>().map(|text| (*text).to_owned()));
    text.unwrap_or_else(|| "a panic with no text".to_owned())
}

fn judged(case: fn(&Subject) -> bool, make: &Make<'_>) -> Result<bool, String> {
    let run = panic::catch_unwind(AssertUnwindSafe(|| case(&make())));
    run.map_err(|caught| text(&*caught).lines().next().unwrap_or_default().to_owned())
}

fn passes_the_suites(make: &Make<'_>) -> bool {
    let suites: [fn(&Make<'_>); 3] = [rig::compute_suite, rig::submit_suite, rig::recovery_suite];
    suites
        .iter()
        .all(|suite| panic::catch_unwind(AssertUnwindSafe(|| suite(make))).is_ok())
}

#[test]
fn the_sound_pair_passes_every_case() {
    for (name, _, case) in CASES {
        assert_eq!(
            judged(case, &rig::sound),
            Ok(true),
            "the sound pair under: {name}"
        );
    }
}

#[test]
fn the_in_memory_pair_passes_every_case_it_can_play() {
    let mut skipped = Vec::new();
    for (name, _, case) in CASES {
        match judged(case, &rig::memory) {
            Ok(true) => {}
            Ok(false) => skipped.push(name),
            Err(rule) => panic!("the in-memory pair under {name}: {rule}"),
        }
    }
    println!("the in-memory pair's controls cannot play: {skipped:?}");
    assert_eq!(
        skipped.len(),
        2,
        "two cases arm an event the in-memory pair has no control for"
    );
}

#[test]
fn the_cases_over_each_variant() {
    let mut by_use: Vec<(Uses, Vec<String>)> = Vec::new();
    let (mut silent, mut passing) = (Vec::new(), 0);
    for (flaw, sentence) in FLAWS {
        let make = move || rig::broken(flaw);
        let suites = passes_the_suites(&make);
        passing += usize::from(suites);
        let failed: Vec<(&str, Uses, String)> = CASES
            .iter()
            .filter_map(|(name, uses, case)| Some((*name, *uses, judged(*case, &make).err()?)))
            .collect();
        let names: Vec<String> = failed
            .iter()
            .map(|(name, uses, rule)| format!("{name} ({uses:?}): {rule}"))
            .collect();
        let mark = if suites {
            "passes the suites"
        } else {
            "fails a suite"
        };
        println!("{flaw:?} [{sentence}] {mark}; cases that fail it: {names:?}");
        if !suites {
            continue;
        }
        match failed.first() {
            None => silent.push(flaw),
            Some((_, uses, _)) => match by_use.iter_mut().find(|(known, _)| known == uses) {
                Some((_, flaws)) => flaws.push(format!("{flaw:?}")),
                None => by_use.push((*uses, vec![format!("{flaw:?}")])),
            },
        }
    }
    println!("{passing} variants pass the three suites");
    for (uses, flaws) in &by_use {
        println!(
            "first failed by a case that uses {uses:?}: {} {flaws:?}",
            flaws.len()
        );
    }
    println!("failed by no case: {} {silent:?}", silent.len());
    assert_eq!(passing, 16, "the variants that pass the three suites");
    assert_eq!(silent, [], "the suite-passing variants that no case fails");
}
