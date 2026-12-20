use super::*;

pub fn seeded_rows(sequences: u64, seeds: u64) {
    println!(
        "seeded\tports\tprovider\tprincipals\tconsumer\tsteps\tnot served\tstops\tOthersRecord\tOthersKey\tWrongRecord\tStaleContent\tPartAsWhole\tdiffer from the second world"
    );
    let by_names = Sides::only(10);
    for (name, ports) in PAIRS {
        for (provider, sides) in [("first", Sides::FIRST), ("other side of 10", by_names)] {
            for third in [false, true] {
                for player in [PORTED, PORTED_LOCAL, BY_ID_ALONE] {
                    let counts = seeded(ports, sides, player, third, seeds, sequences);
                    let principals = if third { 3 } else { 2 };
                    println!(
                        "seeded\t{name}\t{provider}\t{principals}\t{}\t{}",
                        player.name,
                        counted(&counts)
                    );
                }
            }
        }
    }
}

pub fn thirds(sequences: u64, seeds: u64) {
    println!(
        "third\tprovider\tconsumer\thanded wrongly, 2 principals\tdiffer, 2\thanded wrongly, 3 principals\tdiffer, 3\tfound with 2\tfound with 3"
    );
    let providers = [
        ("first", Sides::FIRST),
        ("other side of 1", Sides::only(1)),
        ("other side of 10", Sides::only(10)),
    ];
    let mut players = vec![RULED, AGAIN, PORTED, PORTED_LOCAL, BY_ID_ALONE];
    players.extend(wrong());
    let mut found = vec![(false, false); players.len()];
    for (provider, sides) in providers {
        let run =
            |player: Player, third: bool| seeded(SOUND, sides, player, third, seeds, sequences);
        let base = (run(RULED, false), run(RULED, true));
        for (index, player) in players.iter().enumerate() {
            let (two, three) = (run(*player, false), run(*player, true));
            let finds = |own: &Counts, base: &Counts| {
                own.handed_wrongly() > base.handed_wrongly() || own.differ > base.differ
            };
            let (with_two, with_three) = (finds(&two, &base.0), finds(&three, &base.1));
            found[index].0 |= with_two;
            found[index].1 |= with_three;
            println!(
                "third\t{provider}\t{}\t{}\t{}\t{}\t{}\t{with_two}\t{with_three}",
                player.name,
                two.handed_wrongly(),
                two.differ,
                three.handed_wrongly(),
                three.differ,
            );
        }
    }
    println!("third found\tconsumer\tfound with 2 principals\tfound with 3 principals");
    for (player, (two, three)) in players.iter().zip(found) {
        println!("third found\t{}\t{two}\t{three}", player.name);
    }
}

pub fn field() {
    println!(
        "field\tconsumer\ttrials of 184 it fails, paired by the id alone\tpaired by the id and the binding"
    );
    let flawed = |flaw| Player {
        name: "",
        flaw,
        picks: Picks::RULED,
    };
    let named = [
        (
            "ids from a counter alone",
            flawed(retrieval_wire::flaw::Flaw::CounterAlone),
        ),
        (
            "one id for every request",
            flawed(retrieval_wire::flaw::Flaw::ReusesIds),
        ),
        (
            "takes any request id",
            flawed(retrieval_wire::flaw::Flaw::AnyRequestId),
        ),
        ("ids by the binding", BY_BINDING),
        (
            "bet 18's minted ids, the clock stands still and the draw repeats",
            MINTED[3],
        ),
    ];
    for (name, player) in named {
        let paired = Player {
            picks: Picks {
                pairs_by_binding: true,
                ..player.picks
            },
            ..player
        };
        let (alone, both) = (red_trials(player).len(), red_trials(paired).len());
        println!("field\t{name}\t{alone}\t{both}");
    }
    for player in [PORTED, BY_ID_ALONE, UNNAMED, HEEDS, AHEAD, BET_18] {
        println!("field\t{}\t-\t{}", player.name, red_trials(player).len());
    }
}
