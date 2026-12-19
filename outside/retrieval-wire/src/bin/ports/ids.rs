use super::*;
use retrieval_wire::consumer::Consumer;
use retrieval_wire::handed::Tag as Word;
use retrieval_wire::ported::{COUNTER, COUNTER_BOUND, FRESH, Inside, cancelled, inside};
use retrieval_wire::ruled::Ruled;

pub fn inside_rows() {
    println!(
        "inside\tscene\tports\tprovider\tconsumer\tverdict\titems\twanted\tids twice\ta wrong record\trejections recorded"
    );
    let providers = [
        ("first", Sides::FIRST),
        ("other side of 10", Sides::only(10)),
    ];
    let held_back = "an earlier Find's reply held back past its wait";
    let cancel = "an earlier Find cancelled, the next request in the same millisecond";
    for (scene, cancels) in [(held_back, false), (cancel, true)] {
        for (name, ports) in PAIRS.into_iter().chain(COARSE) {
            for (provider, sides) in providers {
                let of = |player: Player| match cancels {
                    true => cancelled::<Consumer>(ports, sides, player),
                    false => inside::<Consumer>(ports, sides, player),
                };
                let by_rule = match cancels {
                    true => cancelled::<Ruled>(ports, sides, PORTED_LOCAL),
                    false => inside::<Ruled>(ports, sides, PORTED_LOCAL),
                };
                let players = [PORTED, FRESH, BY_ID_ALONE, COUNTER_BOUND, COUNTER];
                let mut rows: Vec<(&str, Inside)> = players
                    .iter()
                    .map(|player| (player.name, of(*player)))
                    .collect();
                rows.push(("the consumer by rule", by_rule));
                for (consumer, row) in rows {
                    let wrong = row.handed.tags.contains(&Word::WrongRecord);
                    println!(
                        "inside\t{scene}\t{name}\t{provider}\t{consumer}\t{}\t{}\t{}\t{}\t{wrong}\t{}",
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
}

pub const COARSE: [(&str, Ports); 5] = [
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
