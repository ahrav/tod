use retrieval_wire::handed::Tag;
use retrieval_wire::scenes::{FIRST, WIDE, WIDE_OTHER};
use retrieval_wire::seeded::judged::{Counts, judged};
use retrieval_wire::sides::{CHOICES, Sides};

const TAGS: [Tag; 6] = [
    Tag::OthersRecord,
    Tag::OthersKey,
    Tag::WrongRecord,
    Tag::StaleContent,
    Tag::PartAsWhole,
    Tag::Nothing,
];

fn row(provider: &str, consumer: &str, seed: u64, sequences: u64, counts: &Counts) {
    let tag = |tag: &Tag| counts.tags.get(tag).copied().unwrap_or(0).to_string();
    let tags: Vec<String> = TAGS.iter().map(tag).collect();
    println!(
        "{provider}\t{consumer}\t{seed}\t{sequences}\t{}\t{}\t{}\t{}\t{}\t{}",
        counts.steps,
        counts.goes,
        counts.stops,
        counts.cancels,
        counts.unbound,
        tags.join("\t"),
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut count = || args.next().and_then(|text| text.parse::<u64>().ok());
    let (sequences, seeds) = (count().unwrap_or(20_000), count().unwrap_or(3));
    let names: Vec<String> = TAGS.iter().map(|tag| format!("{tag:?}")).collect();
    println!(
        "provider\tconsumer\tseed\tsequences\tsteps\tgo\tstop\tcancelled\tunbound\t{}",
        names.join("\t")
    );
    let mut providers = vec![("first".to_owned(), Sides::FIRST)];
    for (choice, _) in CHOICES {
        providers.push((format!("other side of {choice}"), Sides::only(choice)));
    }
    providers.push(("second".to_owned(), Sides::OTHER));
    for (provider, sides) in providers {
        for player in [FIRST, WIDE, WIDE_OTHER] {
            for seed in 1..=seeds {
                let counts = judged(seed, sequences, sides, player);
                row(&provider, player.name, seed, sequences, &counts);
            }
        }
    }
}
