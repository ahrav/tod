use crate::cases::{ALL, ANA, config, need};
use crate::consumer::{Entry, Lacking, Store};
use crate::files::Crash;
use crate::handed::{Asker, Tag, judge};
use crate::host::{ClockKind, DrawKind, under};
use crate::scenes::{Player, start, world};
use crate::seeded::pair::{Counts, Setup, pairs};
use crate::sides::Sides;
use crate::start::Way;
use crate::step::Verdict;
use crate::wire::{Request, Source, Tick};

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
    under(clock, DrawKind::Shared, || {
        let mut world = world(Sides::FIRST, |_| {});
        world.provider.term = laid.term;
        let config = config(&[]);
        let mut consumer = start(&config, player, Store::default());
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
        let handed = judge(&asker, &world.provider, &consumer, &need, &verdict);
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
            ended: consumer.record.iter().filter(ended).count(),
            bound: consumer.binding().is_some(),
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
    let setup = Setup {
        sides,
        way: Way::Claimed,
        kind: Crash::Death,
        player,
        third,
    };
    let mut sum = Counts::default();
    for seed in 1..=seeds {
        let counts = under(ports.0, ports.1, || pairs(seed, sequences, &setup));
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
