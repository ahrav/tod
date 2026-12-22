//! The port's suite over `SourceConnector`, alone and under each `Flaw`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use connector_wire::connector::SourceConnector;
use connector_wire::flaw::Flaw;
use connector_wire::source::{Mode, Source};
use tod_core::ports::connector::{Fault, Stage, conformance};

const RUNS: [u64; 4] = [0, 1, 7, 4_096];

const GREEN: [Flaw; 22] = [
    Flaw::ReadsTwice,
    Flaw::StopsCallingBehindAnOutage,
    Flaw::TrimsTheReference,
    Flaw::ClampsTimes,
    Flaw::GarbledReadsAsEmpty,
    Flaw::PartAndLagStatesPartAlone,
    Flaw::LagUnstatedOnAnEmptyView,
    Flaw::LagUnstatedWithNoWindow,
    Flaw::TruncatedGivenWhole,
    Flaw::LagStatesTheCurrentRevision,
    Flaw::RevisionNamesTheCall,
    Flaw::RevisionIsConstant,
    Flaw::RevisionIsADigest,
    Flaw::ReadsByPrefix,
    Flaw::FoldsCase,
    Flaw::WholeResourceStatesNoWindow,
    Flaw::WidensLongWindows,
    Flaw::StatesAWiderWindowThanItRead,
    Flaw::TruncatesLongContent,
    Flaw::StatesTheSpanOfItsRows,
    Flaw::MovesLongWindows,
    Flaw::PartReachesOutsideTheWindowAsked,
];

fn play(flaw: Option<Flaw>, run: u64) -> bool {
    let (source, clock) = (Arc::new(Source::default()), Arc::new(AtomicU64::new(0)));
    let connector = SourceConnector::new(source.clone(), clock.clone(), flaw);
    let stage = |stage: Stage| match stage {
        Stage::Point {
            resource,
            at,
            bytes,
        } => source.write(resource.as_str(), at.as_millis(), bytes),
        Stage::Clock(at) => clock.store(at.as_millis(), Ordering::SeqCst),
        Stage::Fault(Fault::Denied) => source.set(Mode::Refuses),
        Stage::Fault(Fault::Down) => source.set(Mode::Down),
        Stage::Fault(Fault::InPart) => source.set(Mode::Cut),
        Stage::Fault(Fault::Lag) => source.set(Mode::Lagging),
    };
    catch_unwind(AssertUnwindSafe(|| conformance(&connector, &stage, run))).is_ok()
}

#[test]
fn the_suite_passes_the_connector() {
    for run in RUNS.into_iter().chain([u64::MAX]) {
        assert!(play(None, run), "run {run}");
    }
}

#[test]
fn the_suite_passes_the_listed_flaws() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut green = Vec::new();
    for flaw in Flaw::ALL {
        let passed = RUNS.iter().all(|run| play(Some(flaw), *run));
        let greatest = play(Some(flaw), u64::MAX);
        let word = |passed| if passed { "green" } else { "red" };
        eprintln!(
            "variant {flaw:?} | {} | {} | at the greatest run {}",
            flaw.sentence(),
            word(passed),
            word(greatest)
        );
        if passed {
            green.push(flaw);
            let clamped = flaw == Flaw::ClampsTimes;
            assert_eq!(greatest, !clamped, "{flaw:?} at the greatest run");
        }
    }
    assert_eq!(green, GREEN);
}
