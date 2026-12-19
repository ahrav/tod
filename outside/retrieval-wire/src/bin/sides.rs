use retrieval_wire::cases::{Case, controls, plain, run, under};
use retrieval_wire::flaw::Flaw;
use retrieval_wire::handed::Handed;
use retrieval_wire::restart;
use retrieval_wire::scenes::{FIRST, Player, WIDE, WIDE_OTHER, players, scenes};
use retrieval_wire::sides::{CHOICES, Sides};
use retrieval_wire::twins;

fn providers() -> Vec<(String, Sides)> {
    let mut providers = vec![("first".to_owned(), Sides::FIRST)];
    for (choice, _) in CHOICES {
        providers.push((format!("other side of {choice}"), Sides::only(choice)));
    }
    providers.push(("second".to_owned(), Sides::OTHER));
    providers
}

fn tags(handed: &Handed) -> String {
    let names: Vec<String> = handed.tags.iter().map(|tag| format!("{tag:?}")).collect();
    match names.is_empty() {
        true => "-".to_owned(),
        false => names.join("+"),
    }
}

fn print_cases() {
    let mut cases: Vec<Case> = plain();
    cases.extend(controls());
    println!(
        "cases\tprovider\tconsumer\tred of {}\tred cases",
        cases.len()
    );
    for (name, sides) in providers() {
        for player in [FIRST, WIDE, WIDE_OTHER] {
            let fails =
                |case: &&Case| under(sides, player.picks, || run(case, Flaw::None)).is_err();
            let red: Vec<&str> = cases.iter().filter(fails).map(|case| case.name).collect();
            let list = red.join(" ");
            println!("cases\t{name}\t{}\t{}\t{list}", player.name, red.len());
        }
    }
}

fn print_scenes() {
    println!(
        "scene\tchoice\tscene\tprovider\tconsumer\tverdict\titems\thanded\tfinds\treads\tright"
    );
    for scene in scenes() {
        let sided = [
            ("first", Sides::FIRST),
            ("other", Sides::only(scene.choice)),
            ("second", Sides::OTHER),
        ];
        for (provider, sides) in sided {
            let mut list: Vec<Player> = players(scene.choice);
            list.push(WIDE_OTHER);
            for player in list {
                let handed = (scene.play)(sides, player);
                let right = match (scene.right)(sides, &handed) {
                    true => "right",
                    false => "wrong",
                };
                println!(
                    "scene\t{}\t{}\t{provider}\t{}\t{}\t{}\t{}\t{}\t{}\t{right}",
                    scene.choice,
                    scene.name,
                    player.name,
                    handed.verdict,
                    handed.items,
                    tags(&handed),
                    handed.finds,
                    handed.reads,
                );
            }
        }
    }
}

fn main() {
    print_cases();
    print_scenes();
    twins::print();
    restart::print();
}
