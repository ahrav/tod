use super::*;
use retrieval_wire::consumer::Consumer;
use retrieval_wire::handed::Tag as Word;
use retrieval_wire::ported::{COUNTER, COUNTER_BOUND, FRESH, inside};
use retrieval_wire::ruled::Ruled;

pub fn inside_rows() {
    println!(
        "inside\tports\tprovider\tconsumer\tverdict\titems\twanted\tids twice\ta wrong record\trejections recorded"
    );
    let providers = [
        ("first", Sides::FIRST),
        ("other side of 10", Sides::only(10)),
    ];
    for (name, ports) in PAIRS.into_iter().chain(COARSE) {
        for (provider, sides) in providers {
            let players = [PORTED, FRESH, BY_ID_ALONE, COUNTER_BOUND, COUNTER];
            let mut rows: Vec<(&str, retrieval_wire::ported::Inside)> = players
                .iter()
                .map(|player| (player.name, inside::<Consumer>(ports, sides, *player)))
                .collect();
            rows.push((
                "the consumer by rule",
                inside::<Ruled>(ports, sides, PORTED_LOCAL),
            ));
            for (consumer, row) in rows {
                let wrong = row.handed.tags.contains(&Word::WrongRecord);
                println!(
                    "inside\t{name}\t{provider}\t{consumer}\t{}\t{}\t{}\t{}\t{wrong}\t{}",
                    row.handed.verdict,
                    row.handed.items,
                    row.handed.wanted,
                    row.twice,
                    row.rejected,
                );
            }
        }
    }
}

const COARSE: [(&str, Ports); 5] = [
    (
        "a clock in seconds and a source whose low 80 bits are zero",
        (
            ClockKind::Broken(ClockFault::Seconds),
            DrawKind::Broken(DrawFault::Low80Zero),
        ),
    ),
    (
        "a clock in seconds and a source that gives each draw twice",
        (
            ClockKind::Broken(ClockFault::Seconds),
            DrawKind::Broken(DrawFault::Twice),
        ),
    ),
    (
        "a source whose low 80 bits are zero, alone",
        (ClockKind::Wall, DrawKind::Broken(DrawFault::Low80Zero)),
    ),
    (
        "a clock in seconds, alone",
        (ClockKind::Broken(ClockFault::Seconds), DrawKind::Device),
    ),
    (
        "a source that gives each draw twice, alone",
        (ClockKind::Wall, DrawKind::Broken(DrawFault::Twice)),
    ),
];

pub fn ids(sequences: u64, seeds: u64) {
    println!("ids red\tconsumer\ta trial of 184 that it fails");
    for player in [COUNTER_BOUND, COUNTER] {
        for trial in red_trials(player) {
            println!("ids red\t{}\t{trial}", player.name);
        }
    }
    println!(
        "ids red\t{}\t{} trials of 184",
        FRESH.name,
        red_trials(FRESH).len()
    );
    println!(
        "ids\tports\tprovider\tprincipals\tconsumer\tsteps\tnot served\tstops\tOthersRecord\tOthersKey\tWrongRecord\tStaleContent\tPartAsWhole\tdiffer from the second world"
    );
    let providers = [
        ("first", Sides::FIRST),
        ("other side of 10", Sides::only(10)),
    ];
    let pairs = PAIRS.into_iter().chain(COARSE);
    for (name, ports) in pairs {
        for (provider, sides) in providers {
            for player in [PORTED, FRESH, BY_ID_ALONE, COUNTER_BOUND, COUNTER, BET_18] {
                let counts = seeded(ports, sides, player, true, seeds, sequences);
                println!(
                    "ids\t{name}\t{provider}\t3\t{}\t{}",
                    player.name,
                    counted(&counts)
                );
            }
        }
    }
}
