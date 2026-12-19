use retrieval_wire::controls::{Matrix, matrix, red_trials};
use retrieval_wire::marks::INPUTS;
use retrieval_wire::smallest::{Smallest, least};
use retrieval_wire::wrong::{BET_16, MINTED, MINTED_BOUND};

fn kind(control: &str) -> &'static str {
    match INPUTS.contains(&control) {
        true => "a made input",
        false => "a control of the provider",
    }
}

fn list(names: &[&str]) -> String {
    match names.is_empty() {
        true => "-".to_owned(),
        false => names.join("; "),
    }
}

fn shows(matrix: &Matrix, of: &[usize], control: &str) -> usize {
    let uses = |trial: &usize| matrix.trials[*trial].controls.contains(control);
    let shown = |player: &&usize| matrix.red[**player].iter().any(uses);
    of.iter().filter(shown).count()
}

fn report(tag: &str, matrix: &Matrix, of: &[usize]) {
    let Smallest {
        controls,
        kept,
        added,
        tried,
        unshown,
        plain,
    } = least(matrix, of);
    println!("{tag}\twrong consumers\t{}", of.len());
    println!(
        "{tag}\tcontrols and made inputs seen in the trials\t{}",
        controls.len()
    );
    for (control, players) in &kept {
        let kind = kind(control);
        println!(
            "{tag}\tkeep\t{kind}\t{control}\t{}\t{}",
            players.len(),
            list(players)
        );
    }
    let of_kind = |kind_of: &str| kept.iter().filter(|entry| kind(entry.0) == kind_of).count();
    println!(
        "{tag}\tkept\t{}\tcontrols of the provider {}\tmade inputs {}",
        kept.len(),
        of_kind("a control of the provider"),
        of_kind("a made input")
    );
    println!(
        "{tag}\tsets tried beyond the kept ones\t{tried}\tsmallest additions\t{}",
        added.len()
    );
    for set in &added {
        println!("{tag}\tadd\t{}\t{}", set.len(), list(set));
    }
    for control in &controls {
        if kept.iter().all(|entry| entry.0 != *control) {
            let shown = shows(matrix, of, control);
            println!(
                "{tag}\tleave out\t{}\t{control}\tshows {shown}",
                kind(control)
            );
        }
    }
    println!(
        "{tag}\tturn red with no control\t{}\t{}",
        plain.len(),
        list(&plain)
    );
    println!(
        "{tag}\tturn red in no trial\t{}\t{}",
        unshown.len(),
        list(&unshown)
    );
}

fn main() {
    let matrix = matrix();
    println!(
        "trials\tkept {}\tleft out, the right consumer fails them {}",
        matrix.trials.len(),
        matrix.left_out
    );
    for trial in &matrix.trials {
        let controls: Vec<&str> = trial.controls.iter().copied().collect();
        println!(
            "trial\t{}\t{}\t{}",
            trial.group,
            trial.name,
            list(&controls)
        );
    }
    for (index, player) in matrix.players.iter().enumerate() {
        let red = &matrix.red[index];
        let fewest = red
            .iter()
            .map(|trial| matrix.trials[*trial].controls.len())
            .min();
        let first = red
            .iter()
            .find(|trial| Some(matrix.trials[**trial].controls.len()) == fewest);
        let shown = first.map_or("-".to_owned(), |trial| {
            let trial = &matrix.trials[*trial];
            let controls: Vec<&str> = trial.controls.iter().copied().collect();
            format!("{}\t{}", trial.name, list(&controls))
        });
        println!("red\t{}\t{}\t{shown}", player.name, red.len());
        let mut sets: Vec<Vec<&str>> = red
            .iter()
            .map(|trial| matrix.trials[*trial].controls.iter().copied().collect())
            .collect();
        sets.sort();
        sets.dedup();
        let within = |small: &Vec<&str>, large: &Vec<&str>| {
            small != large && small.iter().all(|name| large.contains(name))
        };
        let least: Vec<&Vec<&str>> = sets
            .iter()
            .filter(|set| !sets.iter().any(|other| within(other, set)))
            .collect();
        for set in least {
            println!("shown by\t{}\t{}", player.name, list(set));
        }
    }
    let all: Vec<usize> = (0..matrix.players.len()).collect();
    let earlier = &all[..all.len() - 1];
    report("bet 16", &matrix, &all[..BET_16]);
    report("bets 16 and 17", &matrix, earlier);
    report("bets 16 to 18", &matrix, &all);
    for player in MINTED.into_iter().chain(MINTED_BOUND) {
        let red = red_trials(player);
        let names: Vec<&str> = red.iter().map(String::as_str).collect();
        println!(
            "minted\t{}\tred trials {}\t{}",
            player.name,
            red.len(),
            list(&names)
        );
    }
}
