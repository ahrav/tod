use retrieval_wire::ends::AGAIN;
use retrieval_wire::files::Crash;
use retrieval_wire::handed::Tag;
use retrieval_wire::restart::rows_for;
use retrieval_wire::scenes::{Player, RULED};
use retrieval_wire::seeded::pair::{Counts, Setup, pairs};
use retrieval_wire::sides::Sides;
use retrieval_wire::start::{WAYS, Way};
use retrieval_wire::wrong::{
    BOTH, BY_BINDING, MINTED, MINTED_BOUND, OWN_LOCAL, RESUMES_LOCAL, wrong,
};

fn summed(seeds: u64, sequences: u64, setup: &Setup) -> Counts {
    let mut sum = Counts::default();
    for seed in 1..=seeds {
        let counts = pairs(seed, sequences, setup);
        sum.steps += counts.steps;
        sum.unserved += counts.unserved;
        sum.stops += counts.stops;
        sum.differ += counts.differ;
        sum.first = sum.first.or(counts.first);
        for (tag, count) in counts.tags {
            *sum.tags.entry(tag).or_default() += count;
        }
    }
    sum
}

fn line(tag: &str, provider: &str, setup: &Setup, counts: &Counts) {
    let of = |tag: Tag| counts.of(tag);
    let first = counts
        .first
        .map_or("-".to_owned(), |first| first.to_string());
    println!(
        "{tag}\t{provider}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{first}",
        setup.way.name(),
        setup.kind.name(),
        setup.player.name,
        counts.steps,
        counts.unserved,
        counts.stops,
        of(Tag::OthersRecord),
        of(Tag::OthersKey),
        of(Tag::WrongRecord),
        of(Tag::StaleContent),
        of(Tag::PartAsWhole),
        counts.differ,
    );
}

fn main() {
    let args: Vec<u64> = std::env::args()
        .skip(1)
        .filter_map(|arg| arg.parse().ok())
        .collect();
    let sequences = args.first().copied().unwrap_or(2_000);
    let seeds = args.get(1).copied().unwrap_or(2);
    println!(
        "pair\tprovider\tway\tcrash\tconsumer\tsteps\tnot served\tstops\tOthersRecord\tOthersKey\tWrongRecord\tStaleContent\tPartAsWhole\tdiffer from the second world\tfirst sequence that differs"
    );
    let providers = [
        ("first", Sides::FIRST),
        ("other side of 1", Sides::only(1)),
        ("other side of 10", Sides::only(10)),
    ];
    let wrong = wrong();
    let first = [RULED, AGAIN, BOTH, OWN_LOCAL, RESUMES_LOCAL];
    let players: Vec<Player> = first.into_iter().chain(wrong.clone()).collect();
    let setup = |sides: Sides, way: Way, kind: Crash, player: Player| Setup {
        sides,
        way,
        kind,
        player,
        third: false,
    };
    let mut seeded = Vec::new();
    for (provider, sides) in providers {
        for player in &players {
            let setup = setup(sides, Way::Claimed, Crash::Death, *player);
            let counts = summed(seeds, sequences, &setup);
            line("pair", provider, &setup, &counts);
            seeded.push((player.name, counts));
        }
    }
    for way in WAYS {
        for kind in [Crash::Death, Crash::Power] {
            for player in [RULED, AGAIN, BOTH] {
                let setup = setup(Sides::FIRST, way, kind, player);
                line("way", "first", &setup, &summed(seeds, sequences, &setup));
            }
        }
    }
    for (provider, sides) in [providers[0], providers[2]] {
        for (way, kind) in [(Way::Claimed, Crash::Death), (Way::Renamed, Crash::Power)] {
            for player in [RULED, BY_BINDING, BOTH] {
                let setup = setup(sides, way, kind, player);
                line("ids", provider, &setup, &summed(seeds, sequences, &setup));
            }
        }
    }
    for (provider, sides) in [providers[0], providers[2]] {
        for player in MINTED.into_iter().chain(MINTED_BOUND) {
            let setup = setup(sides, Way::Claimed, Crash::Death, player);
            line(
                "minted",
                provider,
                &setup,
                &summed(seeds, sequences, &setup),
            );
        }
    }
    println!(
        "found\tconsumer\trows of the restart that learn, of 42\thanded wrongly, seeded over three providers\tdiffer, seeded over three providers\tthe seeded run finds it\tthe rows find it\tfound by"
    );
    let of = |name: &'static str| -> Vec<&Counts> {
        let named = |entry: &&(&str, Counts)| entry.0 == name;
        seeded.iter().filter(named).map(|entry| &entry.1).collect()
    };
    let base = of(RULED.name);
    for player in &wrong {
        let rows = rows_for(&[*player]);
        let learns = rows.iter().filter(|row| row.learned != "nothing").count();
        let own = of(player.name);
        let pairs = || own.iter().zip(&base);
        let by_state = pairs().any(|(own, base)| own.handed_wrongly() > base.handed_wrongly());
        let by_world = pairs().any(|(own, base)| own.differ > base.differ);
        let handed: u64 = own.iter().map(|counts| counts.handed_wrongly()).sum();
        let differ: u64 = own.iter().map(|counts| counts.differ).sum();
        let by = match (by_world, by_state, learns > 0) {
            (true, _, false) => "the seeded run alone, by the second world",
            (false, true, false) => "the seeded run alone, by the provider's state",
            (false, false, true) => "the rows alone",
            (false, false, false) => "neither",
            (_, _, true) => "both",
        };
        let (name, seeded) = (player.name, by_state || by_world);
        let rows = learns > 0;
        println!("found\t{name}\t{learns}\t{handed}\t{differ}\t{seeded}\t{rows}\t{by}");
    }
}
