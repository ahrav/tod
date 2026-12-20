use retrieval_wire::cases::{Case, controls, plain, run, under};
use retrieval_wire::flaw::Flaw;
use retrieval_wire::handed::Tag;
use retrieval_wire::restart::rows_for;
use retrieval_wire::scenes::{RULED, scenes};
use retrieval_wire::seeded::judged::judged;
use retrieval_wire::sides::{CHOICES, Sides};

const TAGS: [Tag; 5] = [
    Tag::OthersRecord,
    Tag::OthersKey,
    Tag::WrongRecord,
    Tag::StaleContent,
    Tag::PartAsWhole,
];

fn providers() -> Vec<(String, Sides)> {
    let mut providers = vec![("first".to_owned(), Sides::FIRST)];
    for (choice, _) in CHOICES {
        providers.push((format!("other side of {choice}"), Sides::only(choice)));
    }
    providers.push(("second".to_owned(), Sides::OTHER));
    providers
}

fn print_cases() {
    let mut cases: Vec<Case> = plain();
    cases.extend(controls());
    println!("cases\tprovider\tred of {}\tred cases", cases.len());
    for (name, sides) in providers() {
        let fails = |case: &&Case| under(sides, RULED.picks, || run(case, Flaw::None)).is_err();
        let red: Vec<&str> = cases.iter().filter(fails).map(|case| case.name).collect();
        println!("cases\t{name}\t{}\t{}", red.len(), red.join(" "));
    }
}

fn print_scenes() {
    println!("scene\tchoice\tscene\tprovider\tverdict\titems\thanded\tfinds\treads\tright");
    for scene in scenes() {
        let sided = [
            ("first", Sides::FIRST),
            ("other", Sides::only(scene.choice)),
            ("second", Sides::OTHER),
        ];
        for (provider, sides) in sided {
            let handed = (scene.play)(sides, RULED);
            let right = match (scene.right)(sides, &handed) {
                true => "right",
                false => "wrong",
            };
            let tags: Vec<String> = handed.tags.iter().map(|tag| format!("{tag:?}")).collect();
            let (choice, name, verdict) = (scene.choice, scene.name, handed.verdict);
            let (items, finds, reads) = (handed.items, handed.finds, handed.reads);
            let tags = tags.join("+");
            println!(
                "scene\t{choice}\t{name}\t{provider}\t{verdict}\t{items}\t{tags}\t{finds}\t{reads}\t{right}"
            );
        }
    }
}

fn print_restart() {
    println!(
        "restart\tprovider\tat the restart\tbind\tverdict\titems\tthe second principal learns"
    );
    for row in rows_for(&[RULED]) {
        let (provider, at, bind) = (&row.provider, row.at.name(), row.bind);
        let (verdict, items, learned) = (row.verdict, row.items, &row.learned);
        println!("restart\t{provider}\t{at}\t{bind:?}\t{verdict}\t{items}\t{learned}");
    }
}

fn print_judged(sequences: u64, seeds: u64) {
    let names: Vec<String> = TAGS.iter().map(|tag| format!("{tag:?}")).collect();
    let names = names.join("\t");
    println!("judged\tprovider\tsteps\tgo\tstop\tcancelled\tunbound\t{names}");
    for (provider, sides) in providers() {
        let mut sums = [0; 10];
        for seed in 1..=seeds {
            let counts = judged(seed, sequences, sides, RULED);
            let tag = |tag: Tag| counts.tags.get(&tag).copied().unwrap_or(0);
            let head = [
                counts.steps,
                counts.goes,
                counts.stops,
                counts.cancels,
                counts.unbound,
            ];
            let row = [head.as_slice(), &TAGS.map(tag)].concat();
            for (sum, count) in sums.iter_mut().zip(row) {
                *sum += count;
            }
        }
        let sums: Vec<String> = sums.iter().map(u64::to_string).collect();
        println!("judged\t{provider}\t{}", sums.join("\t"));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut count = || args.next().and_then(|text| text.parse::<u64>().ok());
    let (sequences, seeds) = (count().unwrap_or(20_000), count().unwrap_or(3));
    print_cases();
    print_scenes();
    print_restart();
    print_judged(sequences, seeds);
}
