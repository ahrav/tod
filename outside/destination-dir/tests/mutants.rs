use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use destination_dir::broken::{Broken, Fault, ReopeningBroken, held_under};
use destination_dir::further;
use destination_dir::scratch::Scratch;
use tod_core::ports::destination::{Destination, conformance, conformance_shared};
use tod_core::records::{DestinationId, OperationId};

const CORE: [&[u8]; 2] = [b"first\0\xff wording\r\n", b"second wording"];
const PLAIN: [&[u8]; 2] = [b"one", b"two"];

fn to(text: &str) -> DestinationId {
    DestinationId::new(text).expect("a valid destination")
}

fn caught(run: impl FnOnce()) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_else(|| "a panic of another type".to_owned());
        let line = text.lines().next().unwrap_or_default();
        let line = line.rsplit("failed: ").next().unwrap_or(line);
        line.chars().take(150).collect()
    })
}

fn suites(
    root: &Path,
    fault: Fault,
    first: &dyn Destination,
    second: &dyn Destination,
    payloads: [&[u8]; 2],
    base: u64,
) -> Result<(), String> {
    caught(|| {
        let observe = |id: OperationId| held_under(root, fault, id).expect("the directory reads");
        for (text, run) in [("tracker", 1), ("mail", 3), ("tracker", 5)] {
            conformance(first, &to(text), payloads, &observe, base + run);
            conformance_shared(first, second, &to(text), payloads, &observe, base + run + 1);
        }
    })
}

fn verdicts(fault: Fault) -> Vec<(&'static str, Result<(), String>)> {
    let open = |root: &Path| Broken::open(root, fault).expect("the directory opens");
    let mut verdicts = Vec::new();

    let scratch = Scratch::new("mutants");
    let root = scratch.root();
    let one = Broken::create(&root, fault).expect("a new directory");
    verdicts.push(("one handle", suites(&root, fault, &one, &one, CORE, 0)));
    drop(one);

    let scratch = Scratch::new("mutants");
    let root = scratch.root();
    let (first, second) = (
        Broken::create(&root, fault).expect("a new directory"),
        open(&root),
    );
    verdicts.push((
        "two handles",
        suites(&root, fault, &first, &second, CORE, 10),
    ));
    drop((first, second));
    let (first, second) = (open(&root), open(&root));
    verdicts.push(("new open", suites(&root, fault, &first, &second, CORE, 20)));
    drop((first, second));

    let scratch = Scratch::new("mutants");
    let root = scratch.root();
    drop(Broken::create(&root, Fault::EveryReceiptEqual).expect("a new directory"));
    let each = ReopeningBroken::new(&root, fault);
    verdicts.push(("reopening", suites(&root, fault, &each, &each, CORE, 30)));

    for (label, payloads) in [("plain", PLAIN), ("swapped", [CORE[1], CORE[0]])] {
        let scratch = Scratch::new("mutants");
        let root = scratch.root();
        let (first, second) = (
            Broken::create(&root, fault).expect("a new directory"),
            open(&root),
        );
        verdicts.push((label, suites(&root, fault, &first, &second, payloads, 40)));
    }
    verdicts
}

fn first_further(fault: Fault) -> Option<String> {
    let failed = further::CASES.iter().find_map(|(name, case)| {
        let scratch = Scratch::new("further");
        let root = scratch.root();
        let first = Broken::create(&root, fault).expect("a new directory");
        let second = Broken::open(&root, fault).expect("the directory opens");
        let observe = |id: OperationId| held_under(&root, fault, id).expect("the directory reads");
        let verdict = caught(|| case(&first, &second, &to("tracker"), &observe, 50));
        verdict.err().map(|message| format!("{name}: {message}"))
    });
    let opens = || {
        let scratch = Scratch::new("further");
        let root = scratch.root();
        drop(Broken::create(&root, fault).expect("a new directory"));
        let open = || -> Box<dyn Destination> {
            Box::new(Broken::open(&root, fault).expect("the directory opens"))
        };
        let observe = |id: OperationId| held_under(&root, fault, id).expect("the directory reads");
        let verdict = caught(|| further::across_opens(&open, &to("tracker"), &observe, 51));
        verdict.err().map(|message| format!("opens: {message}"))
    };
    failed.or_else(opens)
}

/// The variants the suites pass over one handle and over two handles with the core's payloads.
const GREEN: &[Fault] = &[
    Fault::ReplacesWhenLonger,
    Fault::RacesReplace,
    Fault::RacesReplaceAcrossHandles,
    Fault::CutsPayloadAt4096,
    Fault::LengthWrapsAt16Bits,
    Fault::EmptyPayloadHoldsNoWrite,
    Fault::InFlightAbsorbs,
    Fault::LookupNoneForLongWrite,
    Fault::LookupNoneForEmptyWrite,
    Fault::KeyAddsCreatedAt,
    Fault::KeyIsFirstTwoBytes,
    Fault::KeepsTheNewest64,
    Fault::OpenRemovesWrites,
    Fault::DropRemovesOwnWrites,
    Fault::LongLandsThenRefused,
    Fault::LongLandsThenUnavailable,
    Fault::EveryReceiptEqual,
    Fault::RefusesEmptyPayload,
    Fault::RefusesLongPayload,
    Fault::KeyAddsDestination,
];

/// The variants that every further case passes as well: the four that break no sentence of the documents.
const BEHIND: &[Fault] = &[
    Fault::EveryReceiptEqual,
    Fault::RefusesEmptyPayload,
    Fault::RefusesLongPayload,
    Fault::KeyAddsDestination,
];

#[test]
fn each_variant_under_the_suites_and_the_further_cases() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut lines = Vec::new();
    let (mut green, mut behind) = (Vec::new(), Vec::new());
    let mut group = "";
    for (fault, rule, what) in Fault::ALL {
        if *rule != group {
            group = rule;
            lines.push((*rule).to_owned());
        }
        lines.push(format!("  {fault:?}: {what}"));
        let verdicts = verdicts(*fault);
        for (label, verdict) in &verdicts {
            match verdict {
                Ok(()) => lines.push(format!("    {label:<12}GREEN")),
                Err(message) => lines.push(format!("    {label:<12}red ({message})")),
            }
        }
        if verdicts[..2].iter().all(|(_, verdict)| verdict.is_ok()) {
            green.push(*fault);
            match first_further(*fault) {
                Some(message) => lines.push(format!("    further     red ({message})")),
                None => {
                    behind.push(*fault);
                    lines.push("    further     GREEN".to_owned());
                }
            }
        }
    }
    std::panic::set_hook(hook);
    println!("{}", lines.join("\n"));
    println!(
        "{} variants; {} green under the suites: {green:?}",
        Fault::ALL.len(),
        green.len()
    );
    println!(
        "{} green behind the further cases: {behind:?}",
        behind.len()
    );
    assert_eq!(green, GREEN, "the variants the suites pass");
    assert_eq!(behind, BEHIND, "the variants the further cases pass");
}
