use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use retrieval_wire::cases::{ALL, ANA, BEN};
use retrieval_wire::each::Each;
use retrieval_wire::gate::counted::{Phase, Span, Tally};
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::gate::{Change, Gate};
use retrieval_wire::host::{BASE, Ports};
use retrieval_wire::seeded::apart::world_of;
use retrieval_wire::sides::Sides;
use retrieval_wire::step::{Need, Verdict};
use retrieval_wire::wire::{Key, OWN};
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::records::Timestamp;
use tod_kernel::{Kernel, KernelError};

fn key(number: usize) -> Key {
    Key(Box::leak(format!("c{number:02}").into_boxed_str()))
}

#[derive(Clone, Copy)]
struct Lay {
    kept: usize,
    home: bool,
    down: bool,
    deep: bool,
    leased: bool,
    /// The period in microseconds at which a second thread renews the lease while the call runs.
    renew_every: Option<u64>,
}

struct Played {
    items: usize,
    spent: [Tally; 6],
    spans: [Span; 6],
    nanos: u64,
    error: Option<KernelError>,
    renewals: u64,
}

fn play(lay: Lay, on: &Store, ports: &Ports) -> Played {
    let (mut world, config) = world_of(Sides::FIRST, None, false);
    let gate = Gate::over_kernel_on(&config, &ALL, &[ANA, BEN], on);
    let mut base = gate.held().clone();
    base.deep = lay.deep;
    if lay.kept == 1 {
        base.claims.remove(&Key("o2"));
    }
    for number in 0..lay.kept.saturating_sub(2) {
        base.apply(Change::Add(key(number), ANA));
    }
    let own: Vec<Key> = base.claims.keys().copied().collect();
    for key in own.into_iter().filter(|key| lay.home && *key != Key("o3")) {
        base.homes.insert(key, ANA);
    }
    gate.restore(&base);
    if lay.down {
        world.provider.controls.down.insert(OWN);
    }
    let consumer = Each::with_ids_on_bind(config, ports.clone()).by_the_records(gate.clone());
    let mut consumer = match lay.leased {
        true => consumer.checking_the_lease(),
        false => consumer,
    };
    let need = Need {
        query: "orion",
        sources: ALL.to_vec(),
        needed: Vec::new(),
        limit: 9,
        wait: 5,
        tries: 1,
    };
    let stop = Arc::new(AtomicBool::new(false));
    let renewals = Arc::new(AtomicU64::new(0));
    let renewer = lay.renew_every.map(|period| {
        let backed = gate.backed().expect("a gate over the kernel");
        let world = backed.world();
        let holder = Kernel::new(world.shelf.ports(), world.kernel_worker());
        let lease = world.leases[ANA].clone();
        let (stop, renewals) = (Arc::clone(&stop), Arc::clone(&renewals));
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                let renewed = holder.renew(&lease).is_ok();
                renewals.fetch_add(u64::from(renewed), Ordering::SeqCst);
                std::thread::sleep(Duration::from_micros(period));
            }
        })
    });
    let cost = gate.cost();
    let started = Instant::now();
    let verdict = consumer.step(&mut world, ANA, &ALL, Some("s1"), &need);
    let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
    stop.store(true, Ordering::SeqCst);
    if let Some(renewer) = renewer {
        renewer.join().expect("the renewing thread ends");
    }
    let items = match verdict {
        Verdict::Go(evidence) => evidence.items.len(),
        _ => 0,
    };
    let after = gate.cost();
    Played {
        items,
        spent: after.since(&cost),
        spans: after.spans_since(&cost),
        nanos,
        error: consumer.by.records.error.clone(),
        renewals: renewals.load(Ordering::SeqCst),
    }
}

fn stand(home: bool) -> &'static str {
    match home {
        true => "in the task's home compartment",
        false => "each in a compartment of its own",
    }
}

fn cover(down: bool) -> &'static str {
    match down {
        true => "down, so the fallback runs",
        false => "whole",
    }
}

fn counts(ports: &Ports) {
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
            let lay = Lay {
                kept,
                home,
                down,
                deep,
                leased: false,
                renew_every: None,
            };
            let played = play(lay, &Store::Memory, ports);
            let (items, scopes) = (played.items, 1 + usize::from(deep));
            let (stand, cover) = (stand(home), cover(down));
            let mut sum = Tally::default();
            for phase in &Phase::ALL[..4] {
                let at = played.spent[*phase as usize];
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

const PHASES: [Phase; 5] = [
    Phase::Walk,
    Phase::Reread,
    Phase::Check,
    Phase::Expose,
    Phase::Lease,
];

fn micros(nanos: u64) -> String {
    format!("{}.{}", nanos / 1_000, (nanos % 1_000) / 100)
}

fn middle(mut values: Vec<u64>) -> (u64, u64, u64) {
    values.sort_unstable();
    let last = values.len().saturating_sub(1);
    (values[last / 2], values[0], values[last])
}

fn timed(root: PathBuf, calls: usize, ports: &Ports) {
    println!(
        "time\tstore\tkept claims\tthe provider's cover of the own source\tlease checks\tcalls\titems\tgets\tpages\tcommits\tthe call, microseconds: median\tleast\tmost\tin the store's gets: median\tin its pages: median\tin its commits: median\tone get: median\tone commit: median"
    );
    let stores = [Store::Memory, Store::Sqlite(root)];
    for on in &stores {
        for kept in [1, 8, 64] {
            for (down, leased) in [(false, false), (true, false), (false, true)] {
                let lay = Lay {
                    kept,
                    home: true,
                    down,
                    deep: false,
                    leased,
                    renew_every: None,
                };
                let plays: Vec<Played> = (0..calls).map(|_| play(lay, on, ports)).collect();
                let sum = |pick: fn(&Tally) -> u64| {
                    let of = |played: &Played| PHASES.map(|at| pick(&played.spent[at as usize]));
                    of(&plays[0]).iter().sum::<u64>()
                };
                let span = |pick: fn(&Span) -> u64| {
                    let of = |played: &Played| {
                        let each = PHASES.map(|at| pick(&played.spans[at as usize]));
                        each.iter().sum::<u64>()
                    };
                    middle(plays.iter().map(of).collect()).0
                };
                let (gets, pages, commits) = (
                    sum(|tally| tally.gets),
                    sum(|tally| tally.pages),
                    sum(|tally| tally.commits),
                );
                let (call, least, most) = middle(plays.iter().map(|played| played.nanos).collect());
                let (in_gets, in_pages, in_commits) = (
                    span(|span| span.gets),
                    span(|span| span.pages),
                    span(|span| span.commits),
                );
                println!(
                    "time\t{}\t{kept}\t{}\t{}\t{calls}\t{}\t{gets}\t{pages}\t{commits}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    on.name(),
                    cover(down),
                    if leased { "at each return" } else { "none" },
                    plays[0].items,
                    micros(call),
                    micros(least),
                    micros(most),
                    micros(in_gets),
                    micros(in_pages),
                    micros(in_commits),
                    micros(in_gets / gets.max(1)),
                    micros(in_commits / commits.max(1)),
                );
            }
        }
    }
}

fn renewed(root: PathBuf, calls: usize, ports: &Ports) {
    println!(
        "renew\tstore\tkept claims\tthe holder renews every, microseconds\tcalls\trenewals that landed while calls ran\tcalls that handed items on\tcalls that ended Contended\tcalls that ended with another error\tcommits refused in the walk\tcommits refused at the put of exposed\tthe call, microseconds: median\tleast\tmost\tthe errors, by kind"
    );
    let stores = [Store::Memory, Store::Sqlite(root)];
    for on in &stores {
        for kept in [1, 8] {
            for renew_every in [None, Some(50_000), Some(5_000), Some(0)] {
                let lay = Lay {
                    kept,
                    home: false,
                    down: false,
                    deep: false,
                    leased: true,
                    renew_every,
                };
                let plays: Vec<Played> = (0..calls).map(|_| play(lay, on, ports)).collect();
                let count = |pick: fn(&Played) -> bool| plays.iter().filter(|at| pick(at)).count();
                let sum = |pick: fn(&Played) -> u64| plays.iter().map(pick).sum::<u64>();
                let (call, least, most) = middle(plays.iter().map(|played| played.nanos).collect());
                let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
                for error in plays.iter().filter_map(|played| played.error.as_ref()) {
                    *kinds.entry(format!("{error:?}")).or_default() += 1;
                }
                let kinds: Vec<String> = kinds
                    .iter()
                    .map(|(kind, count)| format!("{kind} {count}"))
                    .collect();
                let period =
                    renew_every.map_or("no renewal".to_owned(), |period| period.to_string());
                println!(
                    "renew\t{}\t{kept}\t{period}\t{calls}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                    on.name(),
                    sum(|played| played.renewals),
                    count(|played| played.items > 0),
                    count(|played| played.error == Some(KernelError::Contended)),
                    count(|played| played
                        .error
                        .as_ref()
                        .is_some_and(|error| *error != KernelError::Contended)),
                    sum(|played| played.spent[Phase::Walk as usize].refused),
                    sum(|played| played.spent[Phase::Expose as usize].refused),
                    micros(call),
                    micros(least),
                    micros(most),
                    kinds.join(", "),
                );
            }
        }
    }
}

fn main() {
    let ports = Ports {
        clock: Arc::new(InMemoryClock::ticking(Timestamp::from_millis(BASE))),
        entropy: Arc::new(InMemoryEntropy::new(7)),
    };
    let mut args = std::env::args().skip(1);
    match (args.next().as_deref(), args.next(), args.next()) {
        (Some("time"), Some(root), calls) => {
            let calls = calls.and_then(|text| text.parse().ok()).unwrap_or(30);
            timed(PathBuf::from(root), calls, &ports);
        }
        (Some("renew"), Some(root), calls) => {
            let calls = calls.and_then(|text| text.parse().ok()).unwrap_or(30);
            renewed(PathBuf::from(root), calls, &ports);
        }
        _ => counts(&ports),
    }
}
