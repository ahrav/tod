use std::sync::Arc;

use retrieval_wire::cases::{ALL, ANA, BEN};
use retrieval_wire::each::Each;
use retrieval_wire::gate::counted::{Phase, Tally};
use retrieval_wire::gate::{Change, Gate};
use retrieval_wire::host::{BASE, Ports};
use retrieval_wire::seeded::apart::world_of;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::{Need, Verdict};
use retrieval_wire::wire::{Key, OWN};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::records::Timestamp;

fn key(number: usize) -> Key {
    Key(Box::leak(format!("c{number:02}").into_boxed_str()))
}

fn play(kept: usize, home: bool, (down, deep): (bool, bool), ports: &Ports) -> (usize, [Tally; 6]) {
    let (mut world, config) = world_of(Sides::FIRST, None, false);
    let gate = Gate::over_kernel(&config, &ALL, &[ANA, BEN]);
    let mut base = gate.held().clone();
    base.deep = deep;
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

fn main() {
    let ports = Ports {
        clock: Arc::new(InMemoryClock::ticking(Timestamp::from_millis(BASE))),
        entropy: Arc::new(InMemoryEntropy::new(7)),
    };
    println!(
        "cost\tkept claims\tthe claims stand\tthe provider's cover of the own source\tscopes in the chain\titems\tphase\tgate reads\tgets\tpages\tcommits"
    );
    let lays = [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (false, true, false),
        (true, false, true),
        (true, true, true),
    ];
    for kept in [1, 8, 64] {
        for (home, down, deep) in lays {
            let (items, spent) = play(kept, home, (down, deep), &ports);
            let scopes = 1 + usize::from(deep);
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
                    "cost\t{kept}\t{stand}\t{cover}\t{scopes}\t{items}\t{}\t{}\t{}\t{}\t{}",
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
                "cost\t{kept}\t{stand}\t{cover}\t{scopes}\t{items}\tthe call\t{}\t{}\t{}\t{}",
                sum.gate_reads, sum.gets, sum.pages, sum.commits
            );
        }
    }
}
