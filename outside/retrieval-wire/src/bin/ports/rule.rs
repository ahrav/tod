use super::*;
use retrieval_wire::ported::{cell_of, seeded_by_rule, twinned};
use retrieval_wire::ruled::Ruled;

pub fn by_rule(sequences: u64, seeds: u64) {
    println!(
        "rule case\tports\tat the restart\tthe second principal learns\titems\tids twice\tgreen"
    );
    for (name, ports) in PAIRS {
        for at in FORMS {
            let cell = cell_of::<Ruled>(ports, Sides::FIRST, PORTED_LOCAL, at);
            println!(
                "rule case\t{name}\t{}\t{}\t{}\t{}\t{}",
                at.name(),
                cell.learned,
                cell.items,
                cell.twice,
                cell.green(),
            );
        }
    }
    println!(
        "twin\tports\tprovider\tprincipals\tsteps\trequests\tsteps that differ from the flagged consumer\tsequences whose requests differ"
    );
    let providers = [
        ("first", Sides::FIRST),
        ("other side of 10", Sides::only(10)),
    ];
    for (name, ports) in PAIRS {
        for (provider, sides) in providers {
            for third in [false, true] {
                let twins = twinned(ports, sides, third, seeds, sequences);
                let principals = if third { 3 } else { 2 };
                println!(
                    "twin\t{name}\t{provider}\t{principals}\t{}\t{}\t{}\t{}",
                    twins.steps,
                    twins.requests,
                    twins.steps_that_differ,
                    twins.sequences_whose_requests_differ,
                );
            }
        }
    }
    println!(
        "rule seeded\tports\tprovider\tprincipals\tsteps\tnot served\tstops\tOthersRecord\tOthersKey\tWrongRecord\tStaleContent\tPartAsWhole\tdiffer from the second world"
    );
    for (name, ports) in PAIRS {
        for (provider, sides) in providers {
            for third in [false, true] {
                let counts = seeded_by_rule(ports, sides, third, seeds, sequences);
                let principals = if third { 3 } else { 2 };
                println!(
                    "rule seeded\t{name}\t{provider}\t{principals}\t{}",
                    counted(&counts)
                );
            }
        }
    }
}
