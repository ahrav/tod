//! The port's suite over `SourceConnector`, alone and under each `Flaw`.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use connector_wire::connector::SourceConnector;
use connector_wire::flaw::Flaw;
use connector_wire::source::{Mode, Source};
use tod_core::ports::connector::{Fault, Stage, conformance};

const RUNS: [u64; 4] = [0, 1, 7, 4_096];

fn play(flaw: Option<Flaw>, run: u64) -> Result<(), String> {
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
    let played = catch_unwind(AssertUnwindSafe(|| conformance(&connector, &stage, run)));
    played.map_err(|panic| {
        let text = panic.downcast_ref::<String>().cloned();
        let text = text.or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()));
        let text = text.unwrap_or_default();
        let rule = text.lines().last().unwrap_or_default();
        rule.trim()
            .trim_start_matches("assertion `left == right` failed: ")
            .to_owned()
    })
}

#[test]
fn the_suite_passes_the_connector() {
    for run in RUNS.into_iter().chain([u64::MAX]) {
        assert_eq!(play(None, run), Ok(()), "run {run}");
    }
}

#[test]
fn the_suite_over_each_flaw() {
    std::panic::set_hook(Box::new(|_| {}));
    let mut green = Vec::new();
    for flaw in Flaw::ALL {
        let verdicts: Vec<Result<(), String>> =
            RUNS.iter().map(|run| play(Some(flaw), *run)).collect();
        let wide = play(Some(flaw), u64::MAX);
        let first = verdicts.iter().find_map(|verdict| verdict.clone().err());
        let word = first
            .clone()
            .map_or_else(|| String::from("green"), |rule| format!("red: {rule}"));
        let wide = if wide.is_ok() { "green" } else { "red" };
        eprintln!(
            "variant {flaw:?} | {} | {word} | at the greatest run {wide}",
            flaw.sentence()
        );
        if first.is_none() {
            green.push(flaw);
        }
    }
    let _ = std::panic::take_hook();
    eprintln!("variants green {} of {}", green.len(), Flaw::ALL.len());
}
