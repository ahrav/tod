use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use connector_wire::connector::SourceConnector;
use connector_wire::flaw::Flaw;
use connector_wire::rows::{INSIDE_A_READ, Lay, UNREADABLE, further};
use connector_wire::source::{Mode, Source};
use tod_core::ports::connector::{Fault, InMemoryConnector, Stage, conformance};
use tod_core::records::ConnectorName;

const RUNS: [u64; 4] = [0, 1, 7, 4_096];

const KEPT_AS_COMPLETE: [Flaw; 10] = [
    Flaw::GarbledReadsAsEmpty,
    Flaw::LagUnstatedOnAnEmptyView,
    Flaw::LagUnstatedWithNoWindow,
    Flaw::TruncatedGivenWhole,
    Flaw::ReadsByPrefix,
    Flaw::WholeResourceStatesNoWindow,
    Flaw::WidensLongWindows,
    Flaw::StatesAWiderWindowThanItRead,
    Flaw::TruncatesLongContent,
    Flaw::MovesLongWindows,
];

const STILL_GREEN: [Flaw; 9] = [
    Flaw::StopsCallingBehindAnOutage,
    Flaw::TrimsTheReference,
    Flaw::ClampsTimes,
    Flaw::PartAndLagStatesPartAlone,
    Flaw::LagStatesTheCurrentRevision,
    Flaw::RevisionNamesTheCall,
    Flaw::RevisionIsConstant,
    Flaw::RevisionIsADigest,
    Flaw::PartReachesOutsideTheWindowAsked,
];

fn made(flaw: Option<Flaw>, late: bool) -> (Arc<Source>, Arc<AtomicU64>, SourceConnector) {
    let (source, clock) = (Arc::new(Source::default()), Arc::new(AtomicU64::new(0)));
    let connector = SourceConnector::new(source.clone(), clock.clone(), flaw);
    let connector = if late {
        connector.observing_after_the_reply()
    } else {
        connector
    };
    (source, clock, connector)
}

fn staged(source: &Source, clock: &AtomicU64, stage: Stage) {
    match stage {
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
    }
}

fn suite(flaw: Option<Flaw>, late: bool, run: u64) -> bool {
    let (source, clock, connector) = made(flaw, late);
    let stage = |stage: Stage| staged(&source, &clock, stage);
    catch_unwind(AssertUnwindSafe(|| conformance(&connector, &stage, run))).is_ok()
}

fn rows(flaw: Option<Flaw>, late: bool, run: u64) -> Result<Vec<&'static str>, String> {
    let (source, clock, connector) = made(flaw, late);
    let lay = |lay: Lay| {
        match lay {
            Lay::Stage(stage) => staged(&source, &clock, stage),
            Lay::Unreadable => source.set(Mode::Garbled),
            Lay::During(millis) => source.takes(clock.clone(), millis),
        }
        true
    };
    let played = catch_unwind(AssertUnwindSafe(|| further(&connector, &lay, run)));
    played.map_err(|panic| {
        let text = panic.downcast_ref::<String>().cloned();
        let text = text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
        let text = text.unwrap_or_default();
        text.lines().next().unwrap_or_default().to_owned()
    })
}

#[test]
fn the_rows_pass_the_connector() {
    for run in RUNS.into_iter().chain([u64::MAX]) {
        assert_eq!(rows(None, false, run), Ok(Vec::new()), "run {run}");
    }
}

#[test]
fn the_rows_fail_each_flaw_whose_answer_is_kept_as_complete() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut green = Vec::new();
    for flaw in Flaw::ALL {
        let before = RUNS.iter().all(|run| suite(Some(flaw), false, *run));
        let first = RUNS
            .iter()
            .find_map(|run| rows(Some(flaw), false, *run).err());
        let word = |passed| if passed { "green" } else { "red" };
        let at = first.clone().unwrap_or_default();
        eprintln!(
            "row {flaw:?} | suite {} | rows {} | {at}",
            word(before),
            word(first.is_none())
        );
        if before && first.is_none() {
            green.push(flaw);
        }
        if KEPT_AS_COMPLETE.contains(&flaw) {
            assert!(before, "{flaw:?} passes the suite of the tip");
            assert!(first.is_some(), "{flaw:?} fails a row");
        }
    }
    assert_eq!(green, STILL_GREEN);
}

#[test]
fn the_rows_fail_the_connector_that_reads_its_clock_behind_the_reply() {
    std::panic::set_hook(Box::new(|_| {}));
    for run in RUNS {
        assert!(suite(None, true, run), "the suite of the tip passes it");
        let failed = rows(None, true, run).expect_err("a row fails it");
        eprintln!("row ObservesBehindTheReply | suite green | rows red | {failed}");
        assert!(
            failed.contains("no later than the source's read"),
            "{failed}"
        );
    }
}

#[test]
fn the_scripted_connector_passes_each_row_it_can_lay() {
    for run in RUNS.into_iter().chain([u64::MAX]) {
        let name = ConnectorName::new("scripted").expect("a label");
        let connector = InMemoryConnector::new(name);
        let lay = |lay: Lay| match lay {
            Lay::Stage(Stage::Point {
                resource,
                at,
                bytes,
            }) => {
                connector.hold(resource, at, bytes);
                true
            }
            Lay::Stage(Stage::Clock(at)) => {
                connector.set_clock(at);
                true
            }
            Lay::Stage(Stage::Fault(fault)) => {
                connector.fail(fault);
                true
            }
            Lay::Unreadable | Lay::During(_) => false,
        };
        let declined = further(&connector, &lay, run);
        assert_eq!(declined, [INSIDE_A_READ, UNREADABLE], "run {run}");
    }
}
