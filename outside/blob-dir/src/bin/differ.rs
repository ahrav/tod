//! Drives the directory adapter and the in-memory adapter with the same call sequences made from a seed and
//! prints each answer that differs, then the counts.
//!
//! `differ [--seed N] [--sequences N] [--threads N] [--sync full|none]` compares the adapter. With the
//! feature `mutants`, `differ --each-mutant` compares each wrong variant in turn, up to its first sequence
//! with a differing answer.

use std::env;
use std::process::ExitCode;
use std::thread;

use blob_dir::compare::{Tally, run};
use blob_dir::scratch::Scratch;
use blob_dir::sequence::sequence;
use blob_dir::{DirBlobStore, Durability};

struct Options {
    seed: u64,
    sequences: u64,
    threads: u64,
    durability: Durability,
    each_mutant: bool,
}

fn options() -> Result<Options, String> {
    let mut options = Options {
        seed: 1,
        sequences: 10_000,
        threads: 4,
        durability: Durability::Full,
        each_mutant: false,
    };
    let mut words = env::args().skip(1);
    while let Some(word) = words.next() {
        let mut number = || {
            let value = words.next().ok_or(format!("{word} takes a value"))?;
            value
                .parse::<u64>()
                .map_err(|_| format!("{word} takes a number, not {value}"))
        };
        match word.as_str() {
            "--seed" => options.seed = number()?,
            "--sequences" => options.sequences = number()?,
            "--threads" => options.threads = number()?.max(1),
            "--sync" => {
                options.durability = match words.next().as_deref() {
                    Some("full") => Durability::Full,
                    Some("none") => Durability::NoSync,
                    other => return Err(format!("--sync takes full or none, not {other:?}")),
                }
            }
            "--each-mutant" => options.each_mutant = true,
            other => return Err(format!("unknown word {other}")),
        }
    }
    Ok(options)
}

/// The sequences of `seed` whose index is `thread` modulo `threads`, each over a root of its own.
fn part(options: &Options, thread: u64) -> Tally {
    let mut tally = Tally::default();
    for index in (thread..options.sequences).step_by(usize::try_from(options.threads).unwrap_or(1))
    {
        let scratch = Scratch::new("differ");
        let open = || DirBlobStore::new(scratch.path().join("root"), options.durability);
        tally.add(run(index, &sequence(options.seed, index), &open));
    }
    tally
}

fn adapter(options: &Options) -> ExitCode {
    let mut tally = Tally::default();
    thread::scope(|scope| {
        let parts: Vec<_> = (0..options.threads)
            .map(|thread| scope.spawn(move || part(options, thread)))
            .collect();
        for part in parts {
            tally.add(part.join().expect("a part of the comparison"));
        }
    });
    tally.differing.sort();
    for line in &tally.differing {
        println!("{line}");
    }
    println!(
        "seed {}: {} sequences, {} puts, {} batch puts, {} gets, {} bounded reads, {} reopens, {} differing answers",
        options.seed,
        tally.sequences,
        tally.puts,
        tally.batches,
        tally.gets,
        tally.withins,
        tally.reopens,
        tally.differing.len()
    );
    if tally.differing.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(feature = "mutants")]
fn each_mutant(options: &Options) -> ExitCode {
    use blob_dir::broken::{Broken, Mutant};

    let mut silent = 0;
    for mutant in Mutant::ALL {
        let first = (0..options.sequences).find_map(|index| {
            let scratch = Scratch::new("differ");
            let open = || Broken::new(scratch.path().join("root"), options.durability, *mutant);
            run(index, &sequence(options.seed, index), &open)
                .differing
                .into_iter()
                .next()
        });
        match first {
            Some(line) => println!("{}: {line}", mutant.name()),
            None => {
                silent += 1;
                println!(
                    "{}: no differing answer in {} sequences",
                    mutant.name(),
                    options.sequences
                );
            }
        }
    }
    println!(
        "seed {}: {} variants, {silent} with no differing answer in {} sequences",
        options.seed,
        Mutant::ALL.len(),
        options.sequences
    );
    ExitCode::SUCCESS
}

#[cfg(not(feature = "mutants"))]
fn each_mutant(_: &Options) -> ExitCode {
    eprintln!("--each-mutant needs the feature `mutants`");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    match options() {
        Ok(options) if options.each_mutant => each_mutant(&options),
        Ok(options) => adapter(&options),
        Err(usage) => {
            eprintln!("{usage}");
            ExitCode::from(2)
        }
    }
}
