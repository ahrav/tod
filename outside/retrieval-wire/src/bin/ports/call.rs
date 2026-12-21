use super::*;
use retrieval_wire::consumer::Consumer;
use retrieval_wire::handed::Tag as Word;
use retrieval_wire::ported::{PER_STEP, per_call};
use retrieval_wire::ruled::Ruled;

const PER_STEP_BY_ID: Player = Player {
    name: "on the ports, a binding for each step, paired by the id alone",
    flaw: retrieval_wire::flaw::Flaw::None,
    picks: Picks {
        pairs_by_binding: false,
        ..PER_STEP.picks
    },
};

const PER_STEP_ONCE: Player = Player {
    name: "on the ports, a binding for each step, one try a step",
    flaw: retrieval_wire::flaw::Flaw::None,
    picks: Picks {
        one_try: true,
        ..PER_STEP.picks
    },
};

const PER_STEP_FRESH: Player = Player {
    name: "on the ports, a binding for each step, no id twice under one binding",
    flaw: retrieval_wire::flaw::Flaw::None,
    picks: Picks {
        new_id_in_binding: true,
        ..PER_STEP.picks
    },
};

pub fn call(sequences: u64, seeds: u64) {
    println!(
        "call\tscene, with a Bind between the Find and the step\tports\tprovider\tconsumer\tverdict\titems\twanted\tids twice\ta wrong record"
    );
    let providers = [
        ("first", Sides::FIRST),
        ("other side of 10", Sides::only(10)),
    ];
    let held_back = "an earlier Find's reply held back past its wait";
    let cancel = "an earlier Find cancelled";
    for (scene, cancels) in [(held_back, false), (cancel, true)] {
        for (name, ports) in PAIRS.into_iter().chain(ids::COARSE) {
            for (provider, sides) in providers {
                let rows = [
                    (
                        PORTED.name,
                        per_call::<Consumer>(ports, sides, PORTED, cancels),
                    ),
                    (
                        BY_ID_ALONE.name,
                        per_call::<Consumer>(ports, sides, BY_ID_ALONE, cancels),
                    ),
                    (
                        "the consumer by rule",
                        per_call::<Ruled>(ports, sides, PORTED_LOCAL, cancels),
                    ),
                ];
                for (consumer, row) in rows {
                    let wrong = row.handed.tags.contains(&Word::WrongRecord);
                    println!(
                        "call\t{scene}\t{name}\t{provider}\t{consumer}\t{}\t{}\t{}\t{}\t{wrong}",
                        row.handed.verdict, row.handed.items, row.handed.wanted, row.twice,
                    );
                }
            }
        }
    }
    println!(
        "call seeded\tports\tprovider\tprincipals\tconsumer\tsteps\tnot served\tstops\tOthersRecord\tOthersKey\tWrongRecord\tStaleContent\tPartAsWhole\tdiffer from the second world"
    );
    for (name, ports) in PAIRS.into_iter().chain(ids::COARSE) {
        for (provider, sides) in providers {
            for player in [PER_STEP, PER_STEP_ONCE, PER_STEP_FRESH, PER_STEP_BY_ID] {
                let counts = seeded(ports, sides, player, true, seeds, sequences);
                println!(
                    "call seeded\t{name}\t{provider}\t3\t{}\t{}",
                    player.name,
                    counted(&counts)
                );
            }
        }
    }
}
