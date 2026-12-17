//! The blob store port's conformance suite over each wrong variant of the directory adapter. A variant is
//! red where the suite panics and green where it returns. `GREEN` lists the variants green under the
//! suite, and `GREEN_WITH_FURTHER` those green under the suite followed by the cases of `blob_dir::further`.

use std::panic::{self, AssertUnwindSafe};

use blob_dir::Durability;
use blob_dir::broken::{Broken, Mutant, Rule};
use blob_dir::concurrent::hammer;
use blob_dir::further::{further, second_handle};
use blob_dir::scratch::Scratch;
use tod_core::ports::blob_store::conformance;

fn caught(cases: impl FnOnce()) -> Option<String> {
    let payload = panic::catch_unwind(AssertUnwindSafe(cases)).err()?;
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

fn verdict(mutant: Mutant, runs: &[u64], with_further: bool) -> Option<String> {
    let scratch = Scratch::new("mutant");
    let store = Broken::new(scratch.path().join("root"), Durability::Full, mutant);
    caught(|| {
        for run in runs {
            conformance(&store, *run);
            if with_further {
                further(&store, *run);
            }
        }
    })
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
    Mutant::NewCompartmentCopiesABlob,
    Mutant::FaultAnswersRefused,
    Mutant::GetSkipsHashCheck,
    Mutant::PutWritesInPlace,
    Mutant::HandleKeepsItsOwnBlobs,
    Mutant::PutRefusesOver64KiB,
];

const GREEN_WITH_FURTHER: &[Mutant] = &[
    Mutant::RepeatKeepsSecondCopy,
    Mutant::FaultAnswersRefused,
    Mutant::GetSkipsHashCheck,
    Mutant::PutWritesInPlace,
    Mutant::HandleKeepsItsOwnBlobs,
];

#[test]
fn the_suite_over_each_wrong_variant() {
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let verdicts: Vec<_> = Mutant::ALL
        .iter()
        .map(|mutant| {
            let suite = verdict(*mutant, &[1, 2], false);
            let one_run = verdict(*mutant, &[1], false);
            (*mutant, suite, one_run, verdict(*mutant, &[1, 2], true))
        })
        .collect();
    panic::set_hook(hook);

    let (mut green, mut green_with_further) = (Vec::new(), Vec::new());
    for (mutant, two_runs, one_run, with_further) in &verdicts {
        let text = |verdict: &Option<String>| match verdict {
            None => "GREEN".to_owned(),
            Some(message) => format!("red ({message})"),
        };
        println!(
            "{} | {:?} | {} | runs 1 and 2: {} | run 1: {} | runs 1 and 2 with the further cases: {}",
            mutant.name(),
            mutant.rule(),
            mutant.what(),
            text(two_runs),
            text(one_run),
            text(with_further)
        );
        if two_runs.is_none() {
            green.push(*mutant);
        }
        if with_further.is_none() {
            green_with_further.push(*mutant);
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
    let stated = |mutant: &&Mutant| mutant.rule() != Rule::Unstated;
    for (label, list) in [
        ("the suite", &green),
        ("the suite and the further cases", &green_with_further),
    ] {
        println!(
            "{label}: stated rules: {} variants, {} green; adapter-defined behavior: {} variants, {} green",
            Mutant::ALL.iter().filter(stated).count(),
            list.iter().filter(stated).count(),
            Mutant::ALL.iter().filter(|mutant| !stated(mutant)).count(),
            list.iter().filter(|mutant| !stated(mutant)).count()
        );
    }
    assert_eq!(green, GREEN, "the green variants are the recorded ones");
    assert_eq!(
        green_with_further, GREEN_WITH_FURTHER,
        "the variants green under the further cases are the recorded ones"
    );
}

#[test]
fn the_case_of_two_handles_refuses_a_handle_that_keeps_its_own_blobs() {
    let scratch = Scratch::new("mutant");
    let root = scratch.path().join("root");
    let handle = || Broken::new(&root, Durability::Full, Mutant::HandleKeepsItsOwnBlobs);
    let (first, second) = (handle(), handle());
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let verdict = caught(|| second_handle(&first, &second, 1));
    panic::set_hook(hook);
    let rule = "a blob put through one handle reads back through the other";
    assert_eq!(verdict.as_deref(), Some(rule));
}

/// Thread timing determines the wrong-answer count, so the test treats the count as diagnostic output.
#[test]
fn the_concurrent_run_over_the_variant_that_writes_in_place() {
    let scratch = Scratch::new("mutant");
    let root = scratch.path().join("root");
    let store = Broken::new(root, Durability::NoSync, Mutant::PutWritesInPlace);
    let wrong = hammer(&store, 8, 200);
    println!(
        "PutWritesInPlace: {} wrong answers of 8 threads over 200 rounds",
        wrong.len()
    );
    if let Some(first) = wrong.first() {
        println!("PutWritesInPlace: the first: {first}");
    }
}
