use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use runner_threads::broken::{BrokenRunner, Fault};
use runner_threads::further::{CASES, Case, SIDES, Script};
use runner_threads::rig::{Rig, tasks};
use tod_core::ports::runner::{conformance, conformance_polls};
use tod_core::records::TaskId;

const IDLE_BOUND: u32 = 4_000;
const RACE_RUNS: usize = 20;
const RACY: [Fault; 2] = [
    Fault::ChecksAndRecordsApart,
    Fault::AnswersARequestNoPollHandedOver,
];
const NO_SENTENCE: &str = "no sentence of the documents";

type Verdict = Result<(), String>;
type Verdicts = Vec<(&'static str, Verdict)>;

fn pace() {
    std::thread::sleep(Duration::from_micros(100));
}

fn caught(run: impl FnOnce()) -> Verdict {
    catch_unwind(AssertUnwindSafe(run)).map_err(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
            .unwrap_or_else(|| "a panic of another type".to_owned());
        let line = text.lines().next().unwrap_or_default();
        let line = line.rsplit("failed: ").next().unwrap_or(line);
        line.chars().take(120).collect()
    })
}

fn polls(runner: &BrokenRunner, rig: &Rig, tasks: [TaskId; 2], run: u64) {
    let arm = |script| rig.arm(Script::Suite(script));
    conformance_polls(runner, &arm, &pace, IDLE_BOUND, tasks, run);
}

fn suites(fault: Fault) -> Verdicts {
    let [first, second] = tasks();
    let (both, swapped) = ([first, second], [second, first]);
    let armed = || {
        let rig = Rig::default();
        let runner = BrokenRunner::new(fault, rig.thread_factory());
        (rig, runner)
    };
    vec![
        (
            "submit",
            caught(|| {
                let runner = BrokenRunner::hanging(fault);
                conformance(&runner, both, 1);
                conformance(&runner, swapped, 2);
            }),
        ),
        (
            "second",
            caught(|| {
                conformance(&BrokenRunner::hanging(fault), both, 5);
                conformance(&BrokenRunner::hanging(fault), both, 5);
            }),
        ),
        (
            "polls",
            caught(|| {
                let (rig, runner) = armed();
                polls(&runner, &rig, both, 3);
                polls(&runner, &rig, swapped, 4);
            }),
        ),
        (
            "both",
            caught(|| {
                let (rig, runner) = armed();
                conformance(&runner, both, 6);
                polls(&runner, &rig, both, 7);
            }),
        ),
    ]
}

fn further(fault: Fault, cases: &'static [(&'static str, Case, bool)]) -> Verdicts {
    let cases = (10..).zip(cases);
    let run = |(run, (name, case, _)): (u64, &(&'static str, Case, bool))| {
        let rig = Rig::default();
        let runner = BrokenRunner::new(fault, rig.thread_factory());
        let verdict = caught(|| rig.run(*case, &runner, &pace, IDLE_BOUND, run));
        (*name, verdict)
    };
    cases.map(run).collect()
}

fn green(verdicts: &Verdicts) -> bool {
    verdicts.iter().all(|(_, verdict)| verdict.is_ok())
}

fn failed(cases: &Verdicts) -> Vec<String> {
    let failed = cases.iter().filter_map(|(case, verdict)| {
        let message = verdict.as_ref().err()?;
        Some(format!("{case}: {message}"))
    });
    failed.collect()
}

#[test]
fn the_suites_over_each_wrong_variant() {
    std::panic::set_hook(Box::new(|_| {}));
    let (mut broken, mut passed, mut hidden) = (0, 0, Vec::new());
    let (mut unstated, mut unstated_passed) = (0, 0);
    let failed_of = |cases: &Verdicts| failed(cases);
    let mut group = "";
    for (fault, sentence, what) in Fault::ALL {
        if *sentence != group {
            group = sentence;
            println!("\n{group}");
        }
        println!("  {fault:?}: {what}");
        let verdicts = suites(*fault);
        for (arrangement, verdict) in &verdicts {
            match verdict {
                Ok(()) => println!("    {arrangement:<9} GREEN"),
                Err(message) => println!("    {arrangement:<9} red ({message})"),
            }
        }
        if RACY.contains(fault) {
            let red = (0..RACE_RUNS).filter(|_| !green(&suites(*fault))).count();
            println!("    race      the suites are red in {red} of {RACE_RUNS} further runs");
        }
        let cases = further(*fault, CASES);
        let failed = failed(&cases);
        if failed.is_empty() {
            println!("    further   every case passes");
        } else {
            println!("    further   {}", failed.join(" | "));
        }
        let sides = failed_of(&further(*fault, SIDES));
        if sides.is_empty() {
            println!("    sides     every case passes");
        } else {
            println!("    sides     {}", sides.join(" | "));
        }
        if *sentence == NO_SENTENCE {
            unstated += 1;
            unstated_passed += usize::from(green(&verdicts));
        } else {
            broken += 1;
            passed += usize::from(green(&verdicts));
            if green(&verdicts) && failed.is_empty() {
                hidden.push(*fault);
            }
        }
    }
    let _hook = std::panic::take_hook();
    println!("\n{unstated} variants break no sentence; the suites pass {unstated_passed} of them");
    println!("\n{broken} variants break a stated sentence; the suites pass {passed} of them");
    println!("green behind the further cases as well: {hidden:?}");
    assert!(hidden.is_empty(), "a further case turns each variant red");
}
