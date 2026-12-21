use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use retrieval_wire::cases::{ALL, ANA};
use retrieval_wire::gate::counted::{Phase, Span, Tally};
use retrieval_wire::gate::shelf::Store;
use retrieval_wire::host::{BASE, Ports};
use retrieval_wire::live::{Lay, Set, set};
use retrieval_wire::step::Verdict;
use tod_core::ports::clock::InMemoryClock;
use tod_core::ports::entropy::InMemoryEntropy;
use tod_core::records::Timestamp;

const PHASES: [Phase; 5] = [
    Phase::Walk,
    Phase::Reread,
    Phase::Check,
    Phase::Expose,
    Phase::Lease,
];

fn micros(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_micros()).unwrap_or(u64::MAX)
}

fn lay(kept: usize) -> Lay {
    Lay {
        kept,
        home: true,
        down: false,
        ruled: true,
        fresh: false,
        pause_micros: 0,
    }
}

fn called(made: &mut Set) -> String {
    let cost = made.gate.cost();
    let began = Instant::now();
    let verdict = made
        .consumer
        .step(&mut made.world, ANA, &ALL, Some("s1"), &made.need);
    let call = micros(began);
    let after = made.gate.cost();
    let (spent, spans) = (after.since(&cost), after.spans_since(&cost));
    let items = match verdict {
        Verdict::Go(evidence) => evidence.items.len(),
        _ => 0,
    };
    let count = |pick: fn(&Tally) -> u64| {
        PHASES
            .map(|at| pick(&spent[at as usize]))
            .iter()
            .sum::<u64>()
    };
    let span = |pick: fn(&Span) -> u64| {
        PHASES
            .map(|at| pick(&spans[at as usize]))
            .iter()
            .sum::<u64>()
            / 1_000
    };
    let error = made.consumer.by.records.error.clone();
    format!(
        "{call}\t{items}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        count(|tally| tally.gets),
        count(|tally| tally.pages),
        count(|tally| tally.commits),
        span(|span| span.gets),
        span(|span| span.pages),
        span(|span| span.commits),
        error.map_or("none".to_owned(), |error| format!("{error:?}")),
    )
}

fn clear(made: &Set) {
    let backed = made.gate.backed().expect("a gate over the kernel");
    backed.world().clear(ANA);
}

fn main() {
    let ports = Ports {
        clock: Arc::new(InMemoryClock::ticking(Timestamp::from_millis(BASE))),
        entropy: Arc::new(InMemoryEntropy::new(7)),
    };
    let mut args = std::env::args().skip(1);
    let (mode, dir) = (args.next(), args.next());
    let dir = PathBuf::from(dir.expect("a store directory"));
    let mut number = |or: usize| args.next().and_then(|text| text.parse().ok()).unwrap_or(or);
    let (kept, claims) = (number(1), number(0));
    match mode.as_deref() {
        Some("build") => {
            let began = Instant::now();
            let made = set(lay(kept), &Store::Kept(dir), &ports);
            let backed = made.gate.backed().expect("a gate over the kernel");
            let own = made.gate.held().claims.len();
            backed.world().fill(claims.saturating_sub(own));
            println!(
                "build\t{kept}\t{own}\t{}\t{}",
                claims.max(own),
                micros(began)
            );
        }
        Some("call") => {
            let began = Instant::now();
            let mut made = set(lay(kept), &Store::Kept(dir), &ports);
            let opened = micros(began);
            let first = called(&mut made);
            clear(&made);
            let second = called(&mut made);
            clear(&made);
            println!("call\t{kept}\t{opened}\t{first}\t{second}");
        }
        _ => eprintln!("big build <directory> <kept> <claims> | big call <directory> <kept>"),
    }
}
