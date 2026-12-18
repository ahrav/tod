use std::process::ExitCode;

use runner_threads::ThreadRunner;
use runner_threads::broken::{BrokenRunner, Fault};
use runner_threads::compare::{Difference, Subject, Tally, drive};

struct Args {
    seed: u64,
    sequences: u64,
    each_mutant: bool,
    rest: bool,
    variant: Option<Fault>,
}

fn variant(name: &str) -> Result<Fault, String> {
    let named = Fault::ALL
        .iter()
        .find(|(fault, _, _)| format!("{fault:?}") == name);
    named
        .map(|(fault, _, _)| *fault)
        .ok_or(format!("unknown variant {name}"))
}

fn args() -> Result<Args, String> {
    let mut parsed = Args {
        seed: 1,
        sequences: 10_000,
        each_mutant: false,
        rest: true,
        variant: None,
    };
    let mut words = std::env::args().skip(1);
    while let Some(word) = words.next() {
        if word == "--variant" {
            let name = words.next().ok_or("--variant takes a name")?;
            parsed.variant = Some(variant(&name)?);
            continue;
        }
        let mut number = |name: &str| {
            let value = words.next().ok_or(format!("{name} takes a number"))?;
            value
                .parse::<u64>()
                .map_err(|error| format!("{name}: {error}"))
        };
        match word.as_str() {
            "--seed" => parsed.seed = number("--seed")?,
            "--sequences" => parsed.sequences = number("--sequences")?,
            "--each-mutant" => parsed.each_mutant = true,
            "--no-rest" => parsed.rest = false,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(parsed)
}

fn show(found: &Difference) -> String {
    format!(
        "sequence {} call {}: {}: the in-memory runner answers {:?}, the subject {:?}",
        found.sequence, found.call, found.what, found.theirs, found.mine
    )
}

fn right(args: &Args) -> bool {
    let mut tally = Tally::default();
    let subject = |make| match args.variant {
        Some(fault) => Box::new(BrokenRunner::new(fault, make)) as Box<dyn Subject>,
        None => Box::new(ThreadRunner::new(make)),
    };
    for sequence in 0..args.sequences {
        drive(args.seed, sequence, &subject, args.rest, &mut tally);
    }
    let Tally {
        sequences,
        submits,
        polls,
        answers,
        stops,
        differing,
        unread_exit,
        differing_sequences,
        asked,
        idle,
        ended,
        accepted,
        ..
    } = tally;
    let rest = if args.rest { "with" } else { "without" };
    let subject = args
        .variant
        .map_or("the thread runner".to_owned(), |fault| format!("{fault:?}"));
    println!(
        "seed {}: {sequences} sequences over {subject}, {rest} the wait for resting peers",
        args.seed
    );
    println!(
        "  answers compared: {submits} submits, {polls} polls, {answers} answers, {stops} stops"
    );
    println!(
        "  the in-memory runner's polls: {asked} Asked, {idle} Idle, {ended} Ended; its answers: {accepted} Ok"
    );
    println!("  differing answers: {differing}, in {differing_sequences} sequences");
    println!("  of them behind an exit that no poll of the subject read: {unread_exit}");
    println!("  of another kind: {}", differing - unread_exit);
    for (label, first) in [
        ("first", &tally.first),
        ("first of another kind", &tally.first_undeclared),
    ] {
        if let Some(found) = first {
            println!("  {label}: {}", show(found));
        }
    }
    !args.rest || differing == unread_exit
}

fn mutants(args: &Args) {
    let mut unseen = Vec::new();
    for (fault, _, what) in Fault::ALL {
        let subject = |make| Box::new(BrokenRunner::new(*fault, make)) as Box<dyn Subject>;
        let mut tally = Tally::default();
        let mut first = None;
        for sequence in 0..args.sequences {
            let found = drive(args.seed, sequence, &subject, args.rest, &mut tally);
            first = found.into_iter().find(|found| !found.unread_exit);
            if first.is_some() {
                break;
            }
        }
        match first {
            Some(found) => println!("  {fault:?}: {what}\n    {}", show(&found)),
            None => {
                println!(
                    "  {fault:?}: {what}\n    no answer of another kind differs in {} sequences",
                    args.sequences
                );
                unseen.push(*fault);
            }
        }
    }
    let seen = Fault::ALL.len() - unseen.len();
    println!(
        "{seen} of {} variants give a differing answer; none: {unseen:?}",
        Fault::ALL.len()
    );
}

fn main() -> ExitCode {
    let args = match args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("differ: {message}");
            return ExitCode::from(2);
        }
    };
    let agrees = right(&args);
    if args.each_mutant {
        mutants(&args);
    }
    if agrees {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
