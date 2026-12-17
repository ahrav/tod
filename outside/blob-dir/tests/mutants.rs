//! The blob store port's conformance suite over each wrong variant of the directory adapter. A variant is
//! red where the suite panics and green where it returns. The case prints one line a variant and holds the
//! list of green variants to the one recorded here.

use std::panic::{self, AssertUnwindSafe};

use blob_dir::Durability;
use blob_dir::broken::{Broken, Mutant, Rule};
use blob_dir::scratch::Scratch;
use tod_core::ports::blob_store::conformance;

/// The suite over a new store of `mutant`, once for each of `runs`: `None` where every call returns, or the
/// panic's message.
fn verdict(mutant: Mutant, runs: &[u64]) -> Option<String> {
    let scratch = Scratch::new("mutant");
    let store = Broken::new(scratch.path().join("root"), Durability::Full, mutant);
    let suite = || runs.iter().for_each(|run| conformance(&store, *run));
    let payload = panic::catch_unwind(AssertUnwindSafe(suite)).err()?;
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("a panic with no message");
    let first = message.lines().next().unwrap_or_default();
    Some(
        first
            .trim_start_matches("assertion `left == right` failed: ")
            .to_owned(),
    )
}

/// The variants under which the suite returns, called as the core's case calls it, with the runs 1 and 2
/// over one store.
const GREEN: &[Mutant] = &[
    Mutant::HashCoversFirst64KiB,
    Mutant::PutCutsAt4096,
    Mutant::ThirdBlobEvictsFirst,
    Mutant::KeyIsFirstByte,
    Mutant::RepeatOfEmptyRefused,
    Mutant::ThirdPutRemoves,
    Mutant::RepeatKeepsSecondCopy,
    Mutant::CompartmentIsDrawBits,
    Mutant::FaultAnswersRefused,
];

#[test]
fn the_suite_over_each_wrong_variant() {
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let verdicts: Vec<_> = Mutant::ALL
        .iter()
        .map(|mutant| (*mutant, verdict(*mutant, &[1, 2]), verdict(*mutant, &[1])))
        .collect();
    panic::set_hook(hook);

    let mut green = Vec::new();
    for (mutant, two_runs, one_run) in &verdicts {
        let text = |verdict: &Option<String>| match verdict {
            None => "GREEN".to_owned(),
            Some(message) => format!("red ({message})"),
        };
        println!(
            "{} | {:?} | {} | runs 1 and 2: {} | run 1: {}",
            mutant.name(),
            mutant.rule(),
            mutant.what(),
            text(two_runs),
            text(one_run)
        );
        if two_runs.is_none() {
            green.push(*mutant);
        }
    }
    for rule in Rule::ALL {
        let of_rule = |mutant: &&Mutant| mutant.rule() == rule;
        println!(
            "rule {rule:?} ({}): {} variants, {} green",
            rule.text(),
            Mutant::ALL.iter().filter(of_rule).count(),
            green.iter().filter(of_rule).count()
        );
    }
    println!("{} variants, {} green", verdicts.len(), green.len());
    assert_eq!(green, GREEN, "the green variants are the recorded ones");
}
