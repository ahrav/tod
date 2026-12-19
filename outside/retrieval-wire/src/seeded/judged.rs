use std::collections::BTreeMap;

use super::{HIDDEN, Rng, lay};
use crate::cases::{ALL, ANA, NOTES, config, make_with, provider};
use crate::consumer::{BindEnd, Store};
use crate::handed::{Asker, Tag, judge_since};
use crate::provider::{Controls, Edit};
use crate::scenes::Player;
use crate::sides::Sides;
use crate::step::Verdict;
use crate::wire::Key;
use crate::world::World;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub steps: u64,
    pub goes: u64,
    pub stops: u64,
    pub cancels: u64,
    pub unbound: u64,
    pub tags: BTreeMap<Tag, u64>,
    pub first: BTreeMap<Tag, u64>,
}

pub(super) fn more(rng: &mut Rng, world: &mut World) {
    let controls = &mut world.provider.controls;
    if rng.one_in(6) {
        let put = Edit::Put(NOTES, Key("n1"), "orion plan, third draft");
        controls.after_find = vec![Edit::LagReads(NOTES), put];
    }
    if rng.one_in(6) {
        controls.down.insert(NOTES);
        controls.after_find.push(Edit::Up(NOTES));
    }
}

pub fn judged(seed: u64, sequences: u64, sides: Sides, player: Player) -> Counts {
    let mut rng = Rng::new(seed);
    let mut counts = Counts::default();
    let config = config(&HIDDEN);
    let asker = Asker {
        principal: ANA,
        config: &config,
    };
    for sequence in 0..sequences {
        let mut provider = provider();
        provider.sides = sides;
        let mut world = World::new(provider);
        let store = Store {
            starts: sequence,
            ..Store::default()
        };
        let mut consumer = make_with(config.clone(), player.flaw, player.picks, store);
        let bound = consumer.bind(&mut world, ANA, &ALL, None) == BindEnd::Bound;
        for _ in 0..4 {
            let need = lay::need(&mut rng);
            lay::upset(&mut rng, &mut world);
            more(&mut rng, &mut world);
            counts.steps += 1;
            if bound {
                let from = consumer.record.len();
                let kept = consumer.kept_keys();
                let verdict = consumer.gather(&mut world, &need);
                let handed = judge_since(
                    &asker,
                    &world.provider,
                    &consumer,
                    &need,
                    &verdict,
                    from,
                    &kept,
                );
                for tag in handed.tags {
                    *counts.tags.entry(tag).or_default() += 1;
                    counts.first.entry(tag).or_insert(sequence);
                }
                match verdict {
                    Verdict::Go(_) => counts.goes += 1,
                    Verdict::Stop(_) => counts.stops += 1,
                    Verdict::Cancelled => counts.cancels += 1,
                }
            } else {
                counts.unbound += 1;
            }
            world.provider.controls = Controls::default();
            world.cancel_at = None;
        }
    }
    counts
}
