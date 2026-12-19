use crate::cases::{ALL, ANA, config, need};
use crate::consumer::{Consumer, Entry, Lacking, Store};
use crate::files::Crash;
use crate::handed::{Asker, Tag, judge_parts};
use crate::host::{ClockKind, DrawKind, under};
use crate::plays::Plays;
use crate::scenes::{Player, world};
use crate::seeded::pair::{Counts, Setup, Twins, pairs, pairs_by_rule, twins};
use crate::sides::Sides;
use crate::start::Way;
use crate::step::Verdict;
use crate::wire::{OWN, Request, Source, Tick};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Laid {
    pub term: Option<Tick>,
    pub idle: Tick,
    pub ends: bool,
    pub ends_next: u32,
    pub end_after_finds: u32,
    pub refuses: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ending {
    pub verdict: &'static str,
    pub items: usize,
    pub wanted: usize,
    pub binds: usize,
    pub finds: usize,
    pub reads: usize,
    pub ended: usize,
    pub bound: bool,
    pub kept: usize,
    pub wrong: bool,
}

pub fn ending(clock: ClockKind, player: Player, laid: Laid, needed: &[Source]) -> Ending {
    ending_of::<Consumer>(clock, player, laid, needed)
}

pub fn ending_of<C: Plays>(
    clock: ClockKind,
    player: Player,
    laid: Laid,
    needed: &[Source],
) -> Ending {
    under(clock, DrawKind::Shared, || {
        let mut world = world(Sides::FIRST, |_| {});
        world.provider.term = laid.term;
        let mut config = config(&[]);
        let own = |(slot, doc): (&(Source, crate::wire::Key), &crate::provider::Doc)| {
            (slot.0 == OWN).then(|| (slot.1, doc.text.clone()))
        };
        config.own_store = world.provider.docs.iter().filter_map(own).collect();
        let mut consumer = C::start(config.clone(), player, Store::default());
        consumer.bind(&mut world, ANA, &ALL, None);
        world.now += laid.idle;
        world.host.at(world.now);
        if laid.ends {
            world.provider.end_all();
        }
        world.provider.controls.ends_next = laid.ends_next;
        world.provider.controls.end_after_finds = laid.end_after_finds;
        if laid.refuses {
            world.provider.needs_session = true;
        }
        let need = need("orion", needed, 2);
        let verdict = consumer.gather(&mut world, &need);
        let asker = Asker {
            principal: ANA,
            config: &config,
        };
        let (record, kept) = (consumer.record(), consumer.kept_keys());
        let provider = &world.provider;
        let handed = judge_parts(&asker, provider, record, kept, &need, &verdict, 0, &[]);
        let ended =
            |entry: &&Entry| matches!(entry, Entry::Gap(lack) if lack.why == Lacking::Ended);
        let bind = |request: &&Request| matches!(request, Request::Bind(_));
        let wrong = handed.tags.iter().any(|tag| *tag != Tag::Nothing);
        Ending {
            verdict: handed.verdict,
            items: handed.items,
            wanted: handed.wanted,
            binds: world.provider.log.iter().filter(bind).count(),
            finds: handed.finds,
            reads: handed.reads,
            ended: consumer.record().iter().filter(ended).count(),
            bound: consumer.bound(),
            kept: consumer.kept_keys().len(),
            wrong,
        }
    })
}

pub fn seeded(
    ports: (ClockKind, DrawKind),
    sides: Sides,
    player: Player,
    third: bool,
    seeds: u64,
    sequences: u64,
) -> Counts {
    summed(ports, sides, player, third, seeds, sequences, pairs)
}

pub fn seeded_by_rule(
    ports: (ClockKind, DrawKind),
    sides: Sides,
    third: bool,
    seeds: u64,
    sequences: u64,
) -> Counts {
    let player = super::PORTED_LOCAL;
    summed(ports, sides, player, third, seeds, sequences, pairs_by_rule)
}

pub fn twinned(
    ports: (ClockKind, DrawKind),
    sides: Sides,
    third: bool,
    seeds: u64,
    sequences: u64,
) -> Twins {
    let setup = setup(sides, super::PORTED_LOCAL, third);
    let mut sum = Twins::default();
    for seed in 1..=seeds {
        let twins = under(ports.0, ports.1, || twins(seed, sequences, &setup));
        sum.steps += twins.steps;
        sum.requests += twins.requests;
        sum.steps_that_differ += twins.steps_that_differ;
        sum.sequences_whose_requests_differ += twins.sequences_whose_requests_differ;
    }
    sum
}

fn setup(sides: Sides, player: Player, third: bool) -> Setup {
    Setup {
        sides,
        way: Way::Claimed,
        kind: Crash::Death,
        player,
        third,
    }
}

fn summed(
    ports: (ClockKind, DrawKind),
    sides: Sides,
    player: Player,
    third: bool,
    seeds: u64,
    sequences: u64,
    run: fn(u64, u64, &Setup) -> Counts,
) -> Counts {
    let setup = setup(sides, player, third);
    let mut sum = Counts::default();
    for seed in 1..=seeds {
        let counts = under(ports.0, ports.1, || run(seed, sequences, &setup));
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

pub fn verdict_items(verdict: &Verdict) -> usize {
    match verdict {
        Verdict::Go(evidence) => evidence.items.len(),
        _ => 0,
    }
}
