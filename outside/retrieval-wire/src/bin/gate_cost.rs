use std::sync::Arc;

use retrieval_wire::cases::{ALL, ANA, BEN};
use retrieval_wire::each::Each;
use retrieval_wire::gate::counted::{Phase, Tally};
use retrieval_wire::gate::{Change, Gate};
use retrieval_wire::host::Ports;
use retrieval_wire::seeded::apart::world_of;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::{Need, Verdict};
use retrieval_wire::wire::{Key, OWN};

fn key(number: usize) -> Key {
    Key(Box::leak(format!("c{number:02}").into_boxed_str()))
}

fn play(kept: usize, home: bool, down: bool, ports: &Ports) -> (usize, [Tally; 5]) {
    let (mut world, config) = world_of(Sides::FIRST, None, false);
    let gate = Gate::over_kernel(&config, &ALL, &[ANA, BEN]);
    let mut base = gate.held().clone();
    if kept == 1 {
        base.claims.remove(&Key("o2"));
    }
    for number in 0..kept.saturating_sub(2) {
        base.apply(Change::Add(key(number), ANA));
    }
    let own: Vec<Key> = base.claims.keys().copied().collect();
    for key in own.into_iter().filter(|key| home && *key != Key("o3")) {
        base.homes.insert(key, ANA);
    }
    gate.restore(&base);
    if down {
        world.provider.controls.down.insert(OWN);
    }
    let mut consumer = Each::with_ids_on_bind(config, ports.clone()).by_the_records(gate.clone());
    let need = Need {
        query: "orion",
        sources: ALL.to_vec(),
        needed: Vec::new(),
        limit: 9,
        wait: 5,
        tries: 1,
    };
    let cost = gate.cost();
    let verdict = consumer.step(&mut world, ANA, &ALL, Some("s1"), &need);
    let items = match verdict {
        Verdict::Go(evidence) => evidence.items.len(),
        _ => 0,
    };
    (items, gate.cost().since(&cost))
}

fn main() -> std::io::Result<()> {
    let ports = Ports {
        clock: Arc::new(tod_host_os::OsClock::system()),
        entropy: Arc::new(tod_host_os::OsEntropy::system()?),
    };
    println!(
        "cost\tkept claims\tthe claims stand\tthe provider's cover of the own source\titems\tphase\tgate reads\tgets\tpages\tcommits"
    );
    for kept in [1, 8, 64] {
        for (home, down) in [(true, false), (false, false), (true, true), (false, true)] {
            let (items, spent) = play(kept, home, down, &ports);
            let stand = match home {
                true => "in the task's home compartment",
                false => "each in a compartment of its own",
            };
            let cover = match down {
                true => "down, so the fallback runs",
                false => "whole",
            };
            let mut sum = Tally::default();
            for phase in &Phase::ALL[..4] {
                let at = spent[*phase as usize];
                println!(
                    "cost\t{kept}\t{stand}\t{cover}\t{items}\t{}\t{}\t{}\t{}\t{}",
                    phase.name(),
                    at.gate_reads,
                    at.gets,
                    at.pages,
                    at.commits
                );
                sum.gate_reads += at.gate_reads;
                sum.gets += at.gets;
                sum.pages += at.pages;
                sum.commits += at.commits;
            }
            println!(
                "cost\t{kept}\t{stand}\t{cover}\t{items}\tthe call\t{}\t{}\t{}\t{}",
                sum.gate_reads, sum.gets, sum.pages, sum.commits
            );
        }
    }
    Ok(())
}
