//! `differ --seed N --sequences N [--calls N] [--sync] [--each-mutant]` drives the sequences of a seed through
//! the log adapter and the in-memory adapter on four threads and prints each call whose answers differ. With
//! `--each-mutant` it drives every wrong variant until its first differing answer. The status is 1 where the
//! adapter's answers differ.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::{env, process, thread};

use record_log::Durability;
use record_log::compare::{Difference, Tally, run};
use record_log::mutant::Mutant;
use record_log::scratch::Scratch;

struct Args {
    seed: u64,
    sequences: u64,
    calls: usize,
    durability: Durability,
    each_mutant: bool,
}

fn args() -> Args {
    let mut args = Args {
        seed: 1,
        sequences: 10_000,
        calls: 120,
        durability: Durability::Unsynced,
        each_mutant: false,
    };
    let mut words = env::args().skip(1);
    let number = |word: Option<String>| -> u64 {
        word.and_then(|word| word.parse().ok())
            .expect("a number behind the option")
    };
    while let Some(word) = words.next() {
        match word.as_str() {
            "--seed" => args.seed = number(words.next()),
            "--sequences" => args.sequences = number(words.next()),
            "--calls" => args.calls = usize::try_from(number(words.next())).expect("a count"),
            "--sync" => args.durability = Durability::Synced,
            "--each-mutant" => args.each_mutant = true,
            other => panic!("an unknown option: {other}"),
        }
    }
    args
}

/// Drives the sequences over `mutant`. With `first_only` every thread ends once one of them found a difference.
fn drive(args: &Args, mutant: Option<Mutant>, first_only: bool) -> (Tally, Vec<Difference>) {
    let next = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let found = Mutex::new((Tally::default(), Vec::new()));
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let scratch = Scratch::new("differ");
                let path = scratch.log();
                let (mut tally, mut differences) = (Tally::default(), Vec::new());
                loop {
                    let number = next.fetch_add(1, Ordering::SeqCst);
                    if number >= args.sequences || (first_only && stop.load(Ordering::SeqCst)) {
                        break;
                    }
                    let sequence = (args.seed, number, args.calls);
                    let difference = run(sequence, &path, mutant, args.durability, &mut tally);
                    if let Some(difference) = difference {
                        differences.push(difference);
                        stop.store(true, Ordering::SeqCst);
                    }
                }
                let mut found = found.lock().expect("the threads' findings");
                found.0.add(&tally);
                found.1.extend(differences);
            });
        }
    });
    let (tally, mut differences) = found.into_inner().expect("the threads' findings");
    differences.sort_by_key(|difference| difference.sequence);
    (tally, differences)
}

fn main() {
    let args = args();
    if args.each_mutant {
        for mutant in Mutant::ALL {
            let (tally, differences) = drive(&args, Some(*mutant), true);
            let verdict = match differences.first() {
                Some(first) => {
                    let call: String = first.call.chars().take(60).collect();
                    format!(
                        "differs in sequence {} at call {}: {call}",
                        first.sequence, first.at
                    )
                }
                None => format!("no differing answer in {} sequences", tally.sequences),
            };
            println!("{} | {:?} | {verdict}", mutant.name(), mutant.rule());
        }
        return;
    }
    let (tally, differences) = drive(&args, None, false);
    println!(
        "seed {} | sequences {} | calls a sequence {} | {:?}",
        args.seed, args.sequences, args.calls, args.durability
    );
    println!("{tally:?}");
    println!("differing answers: {}", differences.len());
    for difference in differences.iter().take(20) {
        println!("{difference:?}");
    }
    process::exit(i32::from(!differences.is_empty()));
}
