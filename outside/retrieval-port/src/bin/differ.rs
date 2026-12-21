use std::collections::{BTreeMap, BTreeSet};

use retrieval_port::flaw::Flaw;
use retrieval_port::made::source;
use retrieval_port::seeded::{Draws, SOURCES, Step, principals, step};
use retrieval_port::wire::Made;
use retrieval_port::world::{Player, Scripted, Told};
use tod_core::ports::retrieval::{Operation, Staging, VERSION};

const SLOTS: usize = 4;

fn class(mine: Option<&Told>, theirs: Option<&Told>) -> Option<String> {
    let (mine, theirs) = match (mine, theirs) {
        (None, None) => return None,
        (Some(mine), Some(theirs)) => (mine, theirs),
        (Some(_), None) | (None, Some(_)) => {
            return Some("a binding stands in one world alone".to_owned());
        }
    };
    let word = |told: &Told| told.kind.split(' ').take(2).collect::<Vec<_>>().join(" ");
    if mine.kind != theirs.kind {
        return Some(format!("kind: {} | {}", word(mine), word(theirs)));
    }
    let both = mine.every && theirs.every;
    let named = [
        (mine.covers != theirs.covers, "covers"),
        (mine.more != theirs.more, "more"),
        (
            mine.count != theirs.count && both,
            "count, every match inside the limit",
        ),
        (
            mine.count != theirs.count,
            "count, under a part or past the limit",
        ),
        (
            mine.set != theirs.set && both,
            "set of hits, every match inside the limit",
        ),
        (mine.body != theirs.body, mine.kind.as_str()),
        (
            mine.ranked != theirs.ranked && mine.set == theirs.set,
            "order of the same hits",
        ),
    ];
    let first = named.iter().find(|(differs, _)| *differs);
    first.map(|(_, name)| (*name).to_owned())
}

struct Tally {
    answers: u64,
    classes: BTreeMap<String, (u64, String)>,
}

fn run(flaw: Flaw, seed: u64, sequences: u64, steps: usize) -> Tally {
    played(flaw, seed, 0..sequences, steps, false)
}

fn played(
    flaw: Flaw,
    seed: u64,
    sequences: std::ops::Range<u64>,
    steps: usize,
    trace: bool,
) -> Tally {
    let mut tally = Tally {
        answers: 0,
        classes: BTreeMap::new(),
    };
    for sequence in sequences {
        let mut draws = Draws(seed << 32 | sequence);
        let (made, scripted) = (Made::new(flaw), Scripted::default());
        let (mut mine, mut theirs) = (Player::new(&made, SLOTS), Player::new(&scripted, SLOTS));
        let mut opening = Vec::new();
        while opening.len() < 6 {
            let drawn = step(&mut draws, SLOTS);
            if matches!(drawn, Step::Stage(Staging::Record(_))) {
                opening.push(drawn);
            }
        }
        for (slot, identity) in principals().into_iter().enumerate() {
            opening.push(Step::Bind {
                slot,
                identity,
                sources: SOURCES.iter().map(|name| source(name)).collect(),
                operations: BTreeSet::from([Operation::Find, Operation::Read]),
                session: None,
                versions: BTreeSet::from([VERSION]),
            });
        }
        for step in &opening {
            let (told, heard) = (mine.play(step), theirs.play(step));
            if trace {
                println!("opening\t{step:?}\n\tmine\t{told:?}\n\ttheirs\t{heard:?}");
            }
        }
        for place in 0..steps {
            let step = step(&mut draws, SLOTS);
            let (told, heard) = (mine.play(&step), theirs.play(&step));
            if trace {
                println!("{place}\t{step:?}\n\tmine\t{told:?}\n\ttheirs\t{heard:?}");
            }
            tally.answers += u64::from(told.is_some() || heard.is_some());
            if let Some(class) = class(told.as_ref(), heard.as_ref()) {
                let example =
                    format!("seed {seed} sequence {sequence} step {place}: {told:?} | {heard:?}");
                tally.classes.entry(class).or_insert((0, example)).0 += 1;
            }
        }
    }
    tally
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "seeds".to_owned());
    let sequences: u64 = args
        .next()
        .and_then(|count| count.parse().ok())
        .unwrap_or(10_000);
    let steps: usize = args
        .next()
        .and_then(|count| count.parse().ok())
        .unwrap_or(30);
    if mode == "replay" {
        let seed = sequences;
        let sequence = steps as u64;
        played(Flaw::None, seed, sequence..sequence + 1, 30, true);
        return;
    }
    if mode == "seeds" {
        for seed in 1..=5 {
            let tally = run(Flaw::None, seed, sequences, steps);
            let differing: u64 = tally.classes.values().map(|(count, _)| count).sum();
            println!(
                "seed {seed}\tsequences {sequences}\tanswers {}\tdiffering {differing}",
                tally.answers
            );
            for (class, (count, example)) in &tally.classes {
                println!("\t{count}\t{class}\t{example}");
            }
        }
        return;
    }
    let plain = run(Flaw::None, 1, sequences, steps);
    let (mut shown, mut unseen) = (0, 0);
    for flaw in Flaw::ALL {
        let tally = run(*flaw, 1, sequences, steps);
        let fresh = tally.classes.iter().map(|(class, (count, _))| {
            let known = plain.classes.get(class).map_or(0, |(count, _)| *count);
            (class, count.saturating_sub(known))
        });
        let fresh: Vec<_> = fresh.filter(|(_, more)| *more > 0).collect();
        let more: u64 = fresh.iter().map(|(_, more)| more).sum();
        shown += usize::from(more > 0);
        unseen += usize::from(more == 0);
        let first = fresh.first().map_or("", |(class, _)| class.as_str());
        println!("{flaw:?}\t{more}\t{first}");
    }
    println!(
        "variants {}\tshown {shown}\tnot shown {unseen}",
        Flaw::ALL.len()
    );
}
