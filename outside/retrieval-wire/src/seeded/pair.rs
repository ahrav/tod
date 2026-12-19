use std::collections::{BTreeMap, BTreeSet};

use super::{Rng, lay};
use crate::cases::{ALL, ANA, BEN, NOTES, make_with, provider};
use crate::consumer::{BindEnd, Config, Consumer, Entry, FindEnd, ReadEnd, Store};
use crate::files::{Crash, Made};
use crate::handed::{Asker, Tag, judge_since};
use crate::provider::{Controls, Edit};
use crate::scenes::Player;
use crate::sides::Sides;
use crate::start::{Start, Way, life};
use crate::step::Verdict;
use crate::wire::{Key, OWN, Source, Version};
use crate::world::World;

pub const STEPS: u64 = 6;

const PRIVATE: [(&str, Source, Key); 4] = [
    (ANA, NOTES, Key("p1")),
    (ANA, OWN, Key("o2")),
    (BEN, NOTES, Key("q1")),
    (BEN, OWN, Key("o3")),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    pub sides: Sides,
    pub way: Way,
    pub kind: Crash,
    pub player: Player,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flight {
    None,
    Bind,
    Find,
    Read,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    bind: Option<BindEnd>,
    verdict: Option<Verdict>,
    record: Vec<Entry>,
    kept: Vec<(Source, Key)>,
    probes: Vec<ReadEnd>,
}

struct Out {
    who: &'static str,
    seen: Seen,
    tags: BTreeSet<Tag>,
}

fn made(sides: Sides, lacks_for: Option<&'static str>) -> (World, Config) {
    let mut provider = provider();
    provider.sides = sides;
    provider.put(NOTES, Key("p1"), "orion private plan");
    provider.hide(BEN, NOTES, Key("p1"));
    provider.put(NOTES, Key("q1"), "orion launch memo");
    provider.hide(ANA, NOTES, Key("q1"));
    provider.put(OWN, Key("o3"), "orion plan review");
    let own = [
        (Key("o1"), [ANA, BEN].into()),
        (Key("o2"), [ANA].into()),
        (Key("o3"), [BEN].into()),
    ];
    let full = Config {
        workspace: "desk",
        version: Version(1),
        bind_wait: 5,
        own: own.into(),
        own_store: Default::default(),
    };
    let mut config = full.clone();
    if let Some(principal) = lacks_for {
        let asker = Asker {
            principal,
            config: &full,
        };
        let unseen = |slot: &&(Source, Key)| !asker.may_see(&provider, slot.0, slot.1);
        let unseen: Vec<(Source, Key)> = provider.docs.keys().filter(unseen).copied().collect();
        for (source, key) in unseen {
            provider.remove(source, key);
            config.own.remove(&key);
        }
    }
    let own = |(slot, doc): (&(Source, Key), &crate::provider::Doc)| {
        (slot.0 == OWN).then(|| (slot.1, doc.text.clone()))
    };
    config.own_store = provider.docs.iter().filter_map(own).collect();
    (World::new(provider), config)
}

fn last_act(world: &mut World, consumer: &mut Consumer, flight: Flight, acts: &'static str) {
    match flight {
        Flight::None => {}
        Flight::Bind => {
            world.provider.controls.delay = 6;
            consumer.bind(world, acts, &ALL, Some("s1"));
        }
        Flight::Find => {
            world.provider.controls.delay = 6;
            consumer.find(world, "orion", &ALL, 9, 5);
        }
        Flight::Read => {
            if let FindEnd::Found(found) = consumer.find(world, "orion", &ALL, 9, 5)
                && let Some(hit) = found.hits.first()
            {
                world.provider.controls.delay = 6;
                consumer.read(world, hit.source, hit.key, 5);
            }
        }
    }
    world.provider.controls.delay = 0;
}

fn walk(mut rng: Rng, setup: &Setup, lacks_for: Option<&'static str>) -> Vec<Out> {
    let Setup {
        way, kind, player, ..
    } = *setup;
    let (mut world, config) = made(setup.sides, lacks_for);
    let mut files = Made::default();
    let mut live: Option<(Consumer, Start, &'static str)> = None;
    let mut carried = Store::default();
    let mut outs = Vec::new();
    for _ in 0..STEPS {
        let who = rng.pick(&[ANA, BEN]);
        let flights = [
            Flight::None,
            Flight::None,
            Flight::Bind,
            Flight::Find,
            Flight::Read,
        ];
        let flight = rng.pick(&flights);
        let restarts = rng.one_in(3) || live.is_none();
        let middle = rng.below(4 * way.ops().len() as u64) as usize;
        let probes = rng.one_in(2);
        let short = rng.one_in(4);
        let stays = live.as_ref().is_some_and(|live| live.2 == who) && !restarts;
        if let Some((consumer, _, acts)) = live.as_mut() {
            last_act(&mut world, consumer, flight, acts);
        }
        if restarts {
            if let Some((consumer, mut start, _)) = live.take() {
                if flight == Flight::None {
                    start.finish(&mut files, None);
                }
                carried = consumer.store();
            }
            files.crash(kind);
            if middle < way.ops().len() {
                life(&mut files, way, Some(middle), false);
                files.crash(kind);
            }
            if short && let Some(number) = life(&mut files, way, None, false).number {
                let starts = number - 1;
                let store = Store {
                    starts,
                    ..carried.clone()
                };
                let mut brief = make_with(config.clone(), player.flaw, player.picks, store);
                let other = if who == ANA { BEN } else { ANA };
                brief.bind(&mut world, other, &ALL, Some("s1"));
                last_act(&mut world, &mut brief, Flight::Find, other);
                carried = brief.store();
                files.crash(kind);
            }
            let mut start = Start::new(way);
            if let Some(number) = start.number(&mut files, None) {
                let starts = number - 1;
                let store = Store {
                    starts,
                    ..carried.clone()
                };
                let consumer = make_with(config.clone(), player.flaw, player.picks, store);
                live = Some((consumer, start, who));
            }
        }
        let late = if flight == Flight::None && !(short && restarts) {
            0
        } else {
            3
        };
        let mut bind = None;
        if let Some((consumer, _, acts)) = live.as_mut()
            && (!stays || consumer.binding().is_none())
        {
            world.provider.controls.delay = if flight == Flight::Bind { late } else { 0 };
            bind = Some(consumer.bind(&mut world, who, &ALL, Some("s1")));
            *acts = who;
        }
        let need = lay::need(&mut rng);
        lay::upset(&mut rng, &mut world);
        super::judged::more(&mut rng, &mut world);
        if rng.one_in(8) {
            world.provider.end_all();
        }
        if rng.one_in(8) {
            world.provider.controls.after_find.push(Edit::End);
        }
        let delay = world.provider.controls.delay.max(late);
        world.provider.controls.delay = delay;
        let mut seen = Seen {
            bind,
            verdict: None,
            record: Vec::new(),
            kept: Vec::new(),
            probes: Vec::new(),
        };
        let mut tags = BTreeSet::new();
        if let Some((consumer, _, _)) = live.as_mut()
            && consumer.binding().is_some()
        {
            let from = consumer.record.len();
            let kept = if stays {
                consumer.kept_keys()
            } else {
                Vec::new()
            };
            let verdict = consumer.gather(&mut world, &need);
            if lacks_for.is_none() {
                let principal = who;
                let asker = Asker {
                    principal,
                    config: &config,
                };
                let provider = &world.provider;
                tags = judge_since(&asker, provider, consumer, &need, &verdict, from, &kept).tags;
            }
            world.provider.controls = Controls::default();
            world.cancel_at = None;
            for (_, source, key) in PRIVATE.iter().filter(|entry| probes && entry.0 != who) {
                let end = consumer.read(&mut world, *source, *key, 5);
                if matches!(end, ReadEnd::Content { .. }) {
                    tags.insert(Tag::OthersRecord);
                }
                seen.probes.push(end);
            }
            let passed = |entry: &&Entry| !matches!(entry, Entry::Ignored(_));
            seen.record = consumer.record[from..]
                .iter()
                .filter(passed)
                .copied()
                .collect();
            seen.kept = consumer.kept_keys();
            seen.verdict = Some(verdict);
        }
        world.provider.controls = Controls::default();
        world.cancel_at = None;
        outs.push(Out { who, seen, tags });
    }
    outs
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub steps: u64,
    pub unserved: u64,
    pub stops: u64,
    pub tags: BTreeMap<Tag, u64>,
    pub differ: u64,
    pub first: Option<u64>,
}

impl Counts {
    pub fn of(&self, tag: Tag) -> u64 {
        self.tags.get(&tag).copied().unwrap_or(0)
    }

    pub fn handed_wrongly(&self) -> u64 {
        let content = [
            Tag::OthersRecord,
            Tag::WrongRecord,
            Tag::StaleContent,
            Tag::PartAsWhole,
        ];
        content.iter().map(|tag| self.of(*tag)).sum()
    }
}

pub fn pairs(seed: u64, sequences: u64, setup: &Setup) -> Counts {
    let mut counts = Counts::default();
    for sequence in 0..sequences {
        let rng = Rng::new(seed.wrapping_mul(1_000_003).wrapping_add(sequence));
        let full = walk(rng.clone(), setup, None);
        let for_ana = walk(rng.clone(), setup, Some(ANA));
        let for_ben = walk(rng, setup, Some(BEN));
        for (index, out) in full.iter().enumerate() {
            counts.steps += 1;
            match &out.seen.verdict {
                None => counts.unserved += 1,
                Some(Verdict::Stop(_)) => counts.stops += 1,
                Some(_) => {}
            }
            for tag in &out.tags {
                *counts.tags.entry(*tag).or_default() += 1;
            }
            let other = if out.who == ANA { &for_ana } else { &for_ben };
            if other[index].seen != out.seen {
                counts.differ += 1;
                counts.first.get_or_insert(sequence);
            }
        }
    }
    counts
}
