use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Mutex;
use std::thread;

use record_log::clock::fixed_clock;
use record_log::further::update_stores_every_field;
use record_log::mutant::{Mutant, Rule};
use record_log::scratch::Scratch;
use record_log::{Durability, LogStore};
use tod_core::ports::record_store::{conformance, conformance_indexed, conformance_max_version};
use tod_core::records::{Key, Timestamp};

const AT: u64 = 1_800_000_000_123;

fn caught(cases: impl FnOnce()) -> Option<String> {
    let payload = panic::catch_unwind(AssertUnwindSafe(cases)).err()?;
    let message = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or("a panic with no message");
    let first = message.lines().next().unwrap_or_default();
    let first = first.trim_start_matches("assertion `left == right` failed: ");
    Some(first.chars().take(150).collect())
}

fn open(path: &Path, mutant: Option<Mutant>, at: u64) -> LogStore {
    let clock = fixed_clock(Timestamp::from_millis(at));
    let durability = Durability::Unsynced;
    match mutant {
        Some(mutant) => LogStore::open_broken(path, clock, durability, mutant),
        None => LogStore::open(path, clock, durability),
    }
    .expect("the log")
}

fn new_log(scratch: &Scratch) {
    let clock = fixed_clock(Timestamp::from_millis(AT));
    drop(LogStore::create(&scratch.log(), clock, Durability::Unsynced).expect("a new log"));
}

/// The three suite functions over handles of one store value, under the runs of the core's case.
fn one_value(mutant: Option<Mutant>, further: bool) -> Option<String> {
    let scratch = Scratch::new("one-value");
    new_log(&scratch);
    caught(|| {
        let store = open(&scratch.log(), mutant, AT);
        for run in [1, 1 | 1 << 63, 2] {
            conformance(&store, &store.handle(), run);
        }
        for run in [3, 4] {
            conformance_indexed(&store, &store.handle(), &store.stopped(), run);
        }
        let plant = |key: &Key, version: u64| {
            assert!(store.plant(key, version), "the fixture route finds the row");
        };
        conformance_max_version(&store, &plant, 5);
        if further {
            update_stores_every_field(&store, &store.handle(), 9);
        }
    })
}

/// `conformance` and `conformance_indexed` with further opens of the file as the second and the stopped
/// handle. The opens of `conformance_indexed` read a host clock one second below the first value's.
fn two_opens(mutant: Option<Mutant>) -> Option<String> {
    let scratch = Scratch::new("two-opens");
    new_log(&scratch);
    caught(|| {
        let path = scratch.log();
        let store = open(&path, mutant, AT);
        conformance(&store, &open(&path, mutant, AT), 6);
        let other = open(&path, mutant, AT - 1_000);
        let stopped = open(&path, mutant, AT - 1_000).stopped();
        conformance_indexed(&store, &other, &stopped, 7);
    })
}

fn text(verdict: &Option<String>) -> String {
    match verdict {
        None => "GREEN".to_owned(),
        Some(message) => format!("red ({message})"),
    }
}

/// A variant with its verdict over handles of one value, over further opens, and, where both are green, over
/// handles of one value with the further case behind the suite.
type Verdicts = (Mutant, Option<String>, Option<String>, Option<String>);

fn verdicts() -> Vec<Verdicts> {
    let next = Mutex::new(Mutant::ALL.iter().copied());
    let done = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let Some(mutant) = next.lock().expect("the list").next() else {
                        return;
                    };
                    let (one, two) = (one_value(Some(mutant), false), two_opens(Some(mutant)));
                    let further = match (&one, &two) {
                        (None, None) => one_value(Some(mutant), true),
                        _ => Some("not run".to_owned()),
                    };
                    let row = (mutant, one, two, further);
                    done.lock().expect("the verdicts").push(row);
                }
            });
        }
    });
    let mut done = done.into_inner().expect("the verdicts");
    let place = |mutant: Mutant| Mutant::ALL.iter().position(|other| *other == mutant);
    done.sort_by_key(|row| place(row.0));
    done
}

/// The variants under which the suite returns over handles of one value and over further opens of the file.
const GREEN: &[Mutant] = &[
    Mutant::CommitJudgesOutsideTheLock,
    Mutant::ScanReadsTwoStates,
    Mutant::TaskGrantsReset,
    Mutant::UpdateKeepsScopeAndCompartment,
    Mutant::UpdateKeepsScopeGoalVersion,
    Mutant::UpdateKeepsScopeAuthority,
    Mutant::UpdateKeepsScopeBudget,
    Mutant::UpdateKeepsEventTask,
    Mutant::UpdateKeepsEventSubjects,
    Mutant::UpdateKeepsTaskGrants,
    Mutant::UpdateKeepsTaskServes,
    Mutant::UpdateKeepsOperationReceipt,
    Mutant::UpdateKeepsOperationPayloadHash,
    Mutant::UpdateKeepsTraceEndedAt,
    Mutant::UpdateKeepsSubjectKind,
    Mutant::UpdateKeepsLinkEvidence,
    Mutant::UpdateKeepsLinkCheckedCommit,
    Mutant::UpdateKeepsClaimEvidence,
    Mutant::UpdateKeepsClaimStatement,
    Mutant::UpdateKeepsCursorStaleAfter,
    Mutant::UpdateKeepsNoteBody,
    Mutant::UpdateKeepsNoteSubjects,
    Mutant::UpdateKeepsSpendSettled,
    Mutant::UpdateKeepsSpendHolds,
    Mutant::UpdateKeepsConnectionCredentials,
    Mutant::UpdateKeepsConnectionDefinition,
    Mutant::UpdateKeepsScopeParent,
    Mutant::UpdateKeepsEventKind,
    Mutant::UpdateKeepsOperationDestination,
    Mutant::UpdateKeepsTraceTask,
    Mutant::UpdateKeepsTraceRun,
    Mutant::UpdateKeepsTraceKind,
    Mutant::UpdateKeepsTraceModelVersion,
    Mutant::UpdateKeepsTraceInstructionVersion,
    Mutant::UpdateKeepsTracePayloadRef,
    Mutant::UpdateKeepsTraceCost,
    Mutant::UpdateKeepsTraceTrace,
    Mutant::UpdateKeepsTraceInputs,
    Mutant::UpdateKeepsTraceStartedAt,
    Mutant::UpdateKeepsTraceComponent,
    Mutant::UpdateKeepsLinkFrom,
    Mutant::UpdateKeepsLinkTo,
    Mutant::UpdateKeepsLinkKind,
    Mutant::UpdateKeepsClaimSubject,
    Mutant::UpdateKeepsClaimOriginRun,
    Mutant::UpdateKeepsClaimUntrustedOrigin,
    Mutant::UpdateKeepsConnectionConnector,
    Mutant::UpdateKeepsConnectionConnectorVersion,
    Mutant::UpdateKeepsConnectionManifest,
    Mutant::GuardOnlyCommitWritesNoMark,
    Mutant::FailedReadIsOutcomeUnknown,
];

/// The variants under which the suite returns over handles of one value and panics over further opens.
const GREEN_OVER_ONE_VALUE_ONLY: &[Mutant] = &[
    Mutant::SecondOpenReplaysOnce,
    Mutant::NowIsHostClock,
    Mutant::MarkNotInFrame,
    Mutant::CommitWritesNoFrame,
    Mutant::FrameHoldsFirstPutOnly,
    Mutant::FrameVersionsAllOne,
];

/// The variants of `GREEN` under which the further case `update_stores_every_field` returns behind the suite.
const GREEN_WITH_FURTHER: &[Mutant] = &[
    Mutant::CommitJudgesOutsideTheLock,
    Mutant::ScanReadsTwoStates,
    Mutant::GuardOnlyCommitWritesNoMark,
    Mutant::FailedReadIsOutcomeUnknown,
];

#[test]
fn the_suite_over_each_wrong_variant() {
    let hook = panic::take_hook();
    panic::set_hook(Box::new(|_| {}));
    let right = (one_value(None, true), two_opens(None));
    let verdicts = verdicts();
    panic::set_hook(hook);
    assert_eq!(
        right,
        (None, None),
        "the suite and the further case return over the adapter"
    );

    let (mut green, mut one_value_only, mut with_further) = (Vec::new(), Vec::new(), Vec::new());
    for (mutant, one, two, further) in &verdicts {
        println!(
            "{} | {:?} | {} | one value: {} | two opens: {} | with the further case: {}",
            mutant.name(),
            mutant.rule(),
            mutant.what(),
            text(one),
            text(two),
            text(further)
        );
        match (one, two) {
            (None, None) => green.push(*mutant),
            (None, Some(_)) => one_value_only.push(*mutant),
            _ => {}
        }
        if further.is_none() {
            with_further.push(*mutant);
        }
    }
    for rule in Rule::ALL {
        let of_rule = |mutant: &&Mutant| mutant.rule() == rule;
        println!(
            "rule {rule:?} ({}): {} variants, {} green over both, {} green over one value only, {} green with the further case",
            rule.text(),
            Mutant::ALL.iter().filter(of_rule).count(),
            green.iter().filter(of_rule).count(),
            one_value_only.iter().filter(of_rule).count(),
            with_further.iter().filter(of_rule).count()
        );
    }
    let stated = |mutant: &&Mutant| mutant.rule() != Rule::Unstated;
    println!(
        "stated rules: {} variants, {} green over both, {} green over one value only; points left open: {} variants, {} green over both",
        Mutant::ALL.iter().filter(stated).count(),
        green.iter().filter(stated).count(),
        one_value_only.iter().filter(stated).count(),
        Mutant::ALL.iter().filter(|mutant| !stated(mutant)).count(),
        green.iter().filter(|mutant| !stated(mutant)).count()
    );
    println!("green over both: {green:?}");
    println!("green over one value only: {one_value_only:?}");
    println!("green with the further case: {with_further:?}");
    assert_eq!(green, GREEN, "the variants the suite passes");
    assert_eq!(one_value_only, GREEN_OVER_ONE_VALUE_ONLY);
    assert_eq!(with_further, GREEN_WITH_FURTHER);
}
