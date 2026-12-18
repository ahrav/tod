//! `differ --seed N --sequences N [--base N] [--inside] [--each-mutant]` drives the adapter and the port's in-memory
//! adapter with the same seeded call sequences and prints each sequence's first call whose answers differ.
//! With `--inside` every read and acknowledgement passes the start or a position that a read of
//! the same source returned. With `--each-mutant` it drives each variant of the adapter in place of the adapter, up to its first
//! sequence that differs.

use std::process::ExitCode;
use std::sync::Mutex;
use std::thread;

use intake_log::compare::{Difference, Duty, run};
use intake_log::mutant::{Mutant, Rule};

fn number(args: &[String], name: &str, default: u64) -> u64 {
    let at = args.iter().position(|arg| arg == name);
    at.and_then(|at| args.get(at + 1))
        .map_or(default, |text| text.parse().expect("a number"))
}

fn line(difference: &Difference) -> String {
    let duty = if difference.inside {
        "inside"
    } else {
        "outside"
    };
    format!(
        "sequence {}, call {} ({duty} the caller's duty): {}; in-memory {}; adapter {}",
        difference.sequence,
        difference.call,
        difference.what,
        difference.in_memory,
        difference.adapter
    )
}

fn each_mutant(seed: u64, sequences: u64, places: (u64, Duty)) {
    let next = Mutex::new(Mutant::ALL.iter().copied());
    let done = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let Some(mutant) = next.lock().expect("the list").next() else {
                        return;
                    };
                    let (_, differences) = run(seed, sequences, Some(mutant), places, true);
                    let first = differences.into_iter().next();
                    done.lock().expect("the answers").push((mutant, first));
                }
            });
        }
    });
    let mut done = done.into_inner().expect("the answers");
    done.sort_by_key(|row| row.0);
    let (mut same, mut stated_same) = (0, 0);
    for (mutant, first) in &done {
        let rule = mutant.rule();
        match first {
            Some(difference) => println!("{rule:?} {}: {}", mutant.name(), line(difference)),
            None => {
                same += 1;
                stated_same += u64::from(!matches!(rule, Rule::Legal | Rule::Unstated));
                println!(
                    "{rule:?} {}: NO differing answer in {sequences} sequences",
                    mutant.name()
                );
            }
        }
    }
    println!(
        "{} variants under seed {seed}: {} give a differing answer, {same} give none in {sequences} sequences, {stated_same} of those of a stated rule",
        done.len(),
        done.len() - same
    );
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let seed = number(&args, "--seed", 1);
    let sequences = number(&args, "--sequences", 10_000);
    let base = number(&args, "--base", 0);
    let duty = match args.iter().any(|arg| arg == "--inside") {
        true => Duty::Inside,
        false => Duty::Any,
    };
    if args.iter().any(|arg| arg == "--each-mutant") {
        each_mutant(seed, sequences, (base, duty));
        return ExitCode::SUCCESS;
    }
    let (totals, differences) = run(seed, sequences, None, (base, duty), false);
    println!("seed {seed}, base {base}, {duty:?}: {totals:?}");
    for difference in &differences {
        println!("{}", line(difference));
    }
    println!(
        "{} of {} sequences hold a differing answer",
        differences.len(),
        totals.sequences
    );
    if differences.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
