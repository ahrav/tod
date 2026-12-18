//! The blob store port's conformance suite over each wrong variant of the directory adapter. A variant is
//! red where the suite panics and green where it returns. `GREEN` lists the variants green under the
//! suite, `GREEN_WITH_FURTHER` those green under the suite followed by the cases of `blob_dir::further`, and
//! `GREEN_WITH_ALL` those green under the suite followed by `further` and the cases of `blob_dir::newer`.

use std::panic::{self, AssertUnwindSafe};

use blob_dir::Durability;
use blob_dir::broken::{Broken, Mutant, Rule};
use blob_dir::concurrent::hammer;
use blob_dir::further::{further, second_handle};
use blob_dir::newer::newer;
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cases {
    Suite,
    Further,
    All,
}

fn verdict(mutant: Mutant, runs: &[u64], cases: Cases) -> Option<String> {
    let scratch = Scratch::new("mutant");
    let store = Broken::new(scratch.path().join("root"), Durability::Full, mutant);
    caught(|| {
        for run in runs {
            conformance(&store, *run);
            if cases != Cases::Suite {
                further(&store, *run);
            }
            if cases == Cases::All {
                newer(&store, *run);
            }
        }
    })
}

/// The variants under which the suite returns, called as the core's case calls it, with the runs 1 and 2
/// over one store.
const GREEN: &[Mutant] = &[
    Mutant::HashCoversFirst64KiB,
    Mutant::PutCutsAt4096,
    Mutant::KeyIsFirstByte,
    Mutant::RepeatOfEmptyRefused,
    Mutant::RepeatKeepsSecondCopy,
    Mutant::CompartmentIsDrawBits,
    Mutant::FaultAnswersRefused,
    Mutant::GetSkipsHashCheck,
    Mutant::PutWritesInPlace,
    Mutant::HandleKeepsItsOwnBlobs,
    Mutant::PutRefusesOver64KiB,
    Mutant::BatchStoresUpTo16,
    Mutant::BatchSkipsWhenFirstStands,
    Mutant::BatchCutsAt4096,
    Mutant::BatchSkipsEmptyAmongOthers,
    Mutant::BatchOrdersByIndexText,
    Mutant::BatchHashCoversFirst64KiB,
    Mutant::BatchKeepsSecondCopy,
    Mutant::ThirdBatchRemoves,
    Mutant::WithinAbsentAfterMiss,
    Mutant::WithinMissesBatchedBlobs,
    Mutant::WithinKeyIsFirstByte,
    Mutant::WithinFirst4096,
    Mutant::WithinBoundWrapsAt32Bits,
    Mutant::LongerCountsCharacters,
    Mutant::LongerWrapsAt16Bits,
    Mutant::EmptyBlobAbsentAboveZero,
    Mutant::WithinKeepsDefaultBody,
];

const GREEN_WITH_FURTHER: &[Mutant] = &[
    Mutant::RepeatKeepsSecondCopy,
    Mutant::FaultAnswersRefused,
    Mutant::GetSkipsHashCheck,
    Mutant::PutWritesInPlace,
    Mutant::HandleKeepsItsOwnBlobs,
    Mutant::BatchStoresUpTo16,
    Mutant::BatchSkipsWhenFirstStands,
    Mutant::BatchCutsAt4096,
    Mutant::BatchSkipsEmptyAmongOthers,
    Mutant::BatchOrdersByIndexText,
    Mutant::BatchHashCoversFirst64KiB,
    Mutant::BatchKeepsSecondCopy,
    Mutant::ThirdBatchRemoves,
    Mutant::WithinAbsentAfterMiss,
    Mutant::WithinMissesBatchedBlobs,
    Mutant::WithinKeyIsFirstByte,
    Mutant::WithinFirst4096,
    Mutant::WithinBoundWrapsAt32Bits,
    Mutant::LongerCountsCharacters,
    Mutant::LongerWrapsAt16Bits,
    Mutant::EmptyBlobAbsentAboveZero,
    Mutant::WithinKeepsDefaultBody,
];

const GREEN_WITH_ALL: &[Mutant] = &[
    Mutant::RepeatKeepsSecondCopy,
    Mutant::FaultAnswersRefused,
    Mutant::GetSkipsHashCheck,
    Mutant::PutWritesInPlace,
    Mutant::HandleKeepsItsOwnBlobs,
    Mutant::BatchKeepsSecondCopy,
    Mutant::WithinKeepsDefaultBody,
];

#[test]
fn the_suite_over_each_wrong_variant() {
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let verdicts: Vec<_> = Mutant::ALL
        .iter()
        .map(|mutant| {
            [
                verdict(*mutant, &[1, 2], Cases::Suite),
                verdict(*mutant, &[1], Cases::Suite),
                verdict(*mutant, &[1, 2], Cases::Further),
                verdict(*mutant, &[1, 2], Cases::All),
            ]
        })
        .collect();
    panic::set_hook(hook);

    let mut green: [Vec<Mutant>; 4] = Default::default();
    for (mutant, verdicts) in Mutant::ALL.iter().zip(&verdicts) {
        let text = |verdict: &Option<String>| match verdict {
            None => "GREEN".to_owned(),
            Some(message) => format!("red ({message})"),
        };
        println!(
            "{} | {:?} | {} | runs 1 and 2: {} | run 1: {} | runs 1 and 2 with the further cases: {} | runs 1 and 2 with the further and the newer cases: {}",
            mutant.name(),
            mutant.rule(),
            mutant.what(),
            text(&verdicts[0]),
            text(&verdicts[1]),
            text(&verdicts[2]),
            text(&verdicts[3])
        );
        for (list, verdict) in green.iter_mut().zip(verdicts) {
            if verdict.is_none() {
                list.push(*mutant);
            }
        }
    }
    for rule in Rule::ALL {
        let of_rule = |mutant: &&Mutant| mutant.rule() == rule;
        println!(
            "rule {rule:?} ({}): {} variants, {} green under the suite, {} with the further cases, {} with the further and the newer cases",
            rule.text(),
            Mutant::ALL.iter().filter(of_rule).count(),
            green[0].iter().filter(of_rule).count(),
            green[2].iter().filter(of_rule).count(),
            green[3].iter().filter(of_rule).count()
        );
    }
    let older = |mutant: &&Mutant| mutant.rule() != Rule::Unstated && !mutant.rule().is_newer();
    let newer = |mutant: &&Mutant| mutant.rule().is_newer();
    let unstated = |mutant: &&Mutant| mutant.rule() == Rule::Unstated;
    for (label, list) in [
        ("the suite", &green[0]),
        ("the suite and the further cases", &green[2]),
        ("the suite, the further and the newer cases", &green[3]),
    ] {
        println!(
            "{label}: stated rules of put and get: {} variants, {} green; stated rules of put_batch and get_within: {} variants, {} green; adapter-defined behavior: {} variants, {} green",
            Mutant::ALL.iter().filter(older).count(),
            list.iter().filter(older).count(),
            Mutant::ALL.iter().filter(newer).count(),
            list.iter().filter(newer).count(),
            Mutant::ALL.iter().filter(unstated).count(),
            list.iter().filter(unstated).count()
        );
    }
    assert_eq!(green[0], GREEN, "the green variants are the recorded ones");
    assert_eq!(
        green[2], GREEN_WITH_FURTHER,
        "the variants green under the further cases are the recorded ones"
    );
    assert_eq!(
        green[3], GREEN_WITH_ALL,
        "the variants green under the further and the newer cases are the recorded ones"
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
