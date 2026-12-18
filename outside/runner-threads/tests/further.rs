use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use runner_threads::ThreadRunner;
use runner_threads::further::{CASES, SIDES};
use runner_threads::rig::Rig;
use tod_core::ports::runner::InMemoryRunner;

const IDLE_BOUND: u32 = 20_000;

fn pace() {
    std::thread::sleep(Duration::from_micros(100));
}

#[test]
fn every_case_passes_over_the_thread_runner() {
    for (run, (name, case, _)) in (1..).zip(CASES) {
        let rig = Rig::default();
        let runner = ThreadRunner::new(rig.thread_factory());
        println!("  {name}: the thread runner");
        rig.run(*case, &runner, &pace, IDLE_BOUND, run);
    }
}

#[test]
fn every_case_passes_on_one_value_of_the_thread_runner() {
    let rig = Rig::default();
    let runner = ThreadRunner::new(rig.thread_factory());
    for (run, (_, case, _)) in (1..).zip(CASES) {
        rig.run(*case, &runner, &pace, IDLE_BOUND, run);
    }
}

#[test]
fn every_case_with_a_scripted_peer_passes_over_the_in_memory_runner() {
    for (run, (name, case, writes_ahead)) in (1..).zip(CASES) {
        if *writes_ahead {
            println!("  {name}: left out, a scripted peer makes one move for each reply");
            continue;
        }
        let rig = Rig::default();
        let runner = InMemoryRunner::default();
        runner.on_submit(rig.scripted_factory());
        println!("  {name}: the in-memory runner");
        rig.run(*case, &runner, &|| {}, 1, run);
    }
}

#[test]
fn every_side_passes_over_the_thread_runner() {
    for (run, (name, case, _)) in (1..).zip(SIDES) {
        let rig = Rig::default();
        let runner = ThreadRunner::new(rig.thread_factory());
        println!("  {name}: the thread runner");
        rig.run(*case, &runner, &pace, IDLE_BOUND, run);
    }
}

#[test]
fn the_sides_over_the_in_memory_runner() {
    let mut verdicts = Vec::new();
    for (run, (name, case, writes_ahead)) in (1..).zip(SIDES) {
        if *writes_ahead {
            println!("  {name}: left out, a scripted peer makes one move for each reply");
            continue;
        }
        let rig = Rig::default();
        let runner = InMemoryRunner::default();
        runner.on_submit(rig.scripted_factory());
        let run_case = || rig.run(*case, &runner, &|| {}, 2, run);
        let passed = catch_unwind(AssertUnwindSafe(run_case)).is_ok();
        let verdict = if passed { "passes" } else { "fails" };
        println!("  {name}: {verdict} over the in-memory runner");
        verdicts.push(passed);
    }
    let expected = [false, true, false, true];
    assert_eq!(
        verdicts, expected,
        "M, P, Q and R over the in-memory runner"
    );
}
