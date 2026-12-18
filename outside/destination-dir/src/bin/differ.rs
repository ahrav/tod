//! `differ --seed N --sequences M [--sync full|none] [--threads T] [--each-mutant]`

use std::sync::Mutex;

use destination_dir::Durability;
use destination_dir::broken::{BrokenSubject, Fault};
use destination_dir::compare::{Counts, Directory, run};
use destination_dir::scratch::Scratch;
use destination_dir::sequence::Sequence;

struct Options {
    seed: u64,
    sequences: u64,
    durability: Durability,
    threads: u64,
    each_mutant: bool,
}

fn options() -> Options {
    let mut options = Options {
        seed: 1,
        sequences: 1000,
        durability: Durability::Full,
        threads: 4,
        each_mutant: false,
    };
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut number = || -> u64 {
            let value = arguments.next().expect("a value behind the option");
            value.parse().expect("a number")
        };
        match argument.as_str() {
            "--seed" => options.seed = number(),
            "--sequences" => options.sequences = number(),
            "--threads" => options.threads = number().max(1),
            "--each-mutant" => options.each_mutant = true,
            "--sync" => {
                options.durability = match arguments.next().as_deref() {
                    Some("full") => Durability::Full,
                    Some("none") => Durability::None,
                    other => panic!("--sync takes full or none, not {other:?}"),
                };
            }
            other => panic!("an option the differ does not know: {other}"),
        }
    }
    options
}

fn adapter(options: &Options) -> u64 {
    let total = Mutex::new(Counts::default());
    let lines = Mutex::new(Vec::new());
    std::thread::scope(|threads| {
        for worker in 0..options.threads {
            let (total, lines) = (&total, &lines);
            threads.spawn(move || {
                let mut counts = Counts::default();
                for index in (worker..options.sequences).step_by(options.threads as usize) {
                    let scratch = Scratch::new("differ");
                    let mut subject = Directory::create(&scratch.root(), options.durability);
                    let (ran, differences) = run(&Sequence::new(options.seed, index), &mut subject);
                    counts.add(ran);
                    let mut lines = lines.lock().expect("no holder panicked");
                    lines.extend(
                        differences
                            .into_iter()
                            .map(|line| format!("sequence {index}: {line}")),
                    );
                }
                total.lock().expect("no holder panicked").add(counts);
            });
        }
    });
    let total = total.into_inner().expect("no holder panicked");
    let mut lines = lines.into_inner().expect("no holder panicked");
    lines.sort();
    for line in lines.iter().take(40) {
        println!("{line}");
    }
    println!(
        "seed {}: {} sequences, {} deliveries, {} lookups, {} reopens, {} differing answers",
        options.seed,
        options.sequences,
        total.deliveries,
        total.lookups,
        total.reopens,
        total.differing
    );
    total.differing
}

fn each_mutant(options: &Options) {
    let mut silent = Vec::new();
    for (fault, _, _) in Fault::ALL {
        let first = (0..options.sequences).find_map(|index| {
            let scratch = Scratch::new("differ");
            let mut subject = BrokenSubject::create(&scratch.root(), *fault);
            let (_, differences) = run(&Sequence::new(options.seed, index), &mut subject);
            differences.into_iter().next().map(|line| (index, line))
        });
        match first {
            Some((index, line)) => println!("{fault:?}: first differing sequence {index}: {line}"),
            None => {
                silent.push(*fault);
                println!(
                    "{fault:?}: no differing answer in {} sequences",
                    options.sequences
                );
            }
        }
    }
    println!(
        "{} variants, {} with no differing answer: {silent:?}",
        Fault::ALL.len(),
        silent.len()
    );
}

fn main() {
    let options = options();
    if options.each_mutant {
        each_mutant(&options);
    } else if adapter(&options) != 0 {
        std::process::exit(1);
    }
}
